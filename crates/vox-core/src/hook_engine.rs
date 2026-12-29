// 훅 이벤트를 호스트에 돌려줄 stdout(JSON)으로 변환한다. speak 계약은 MCP speak 도구가 맡고,
// 이 엔진은 에이전트가 말할 수 없는 두 순간(권한 요청, 말없이 끝난 긴 턴)에 한해
// 고정 문구 알림 요청(`HookResult.notice`)을 돌려준다. 전송은 호출자(러너)가 한다.
use crate::configuration::{ModeRestriction, VoxConfiguration};
use crate::hook_adapter::HookAdapter;
use crate::hook_event::{HookEvent, HookEventName, HostSource};
use crate::session_state::{now_seconds, project_label, SessionStateStore};
use crate::session_voice_rotation::SessionVoiceStore;
use crate::speech_emotion::SpeechEmotion;
use crate::speech_envelope::SpeechEnvelope;
use crate::speech_lane::SpeechLane;
use crate::speech_request::{SpeechPriority, SpeechRequest};
use crate::voice_catalog::VoiceCatalog;

#[derive(PartialEq)]
enum BriefingAction {
    None,
    Remind,
    Resume,
}

pub struct HookResult {
    pub stdout: Vec<u8>,
    pub submitted: bool,
    pub delivery_error: Option<String>,
    /// 데몬에 바로 보낼 고정 문구 알림. 대부분의 이벤트에서는 `None`이다.
    pub notice: Option<SpeechRequest>,
    /// 데몬에 보낼 제어 명령. 새 프롬프트는 이 세션의 낡은 브리핑을 끊는다.
    pub control: Option<crate::daemon_control::Control>,
}

pub struct HookEngine<'a> {
    session_voices: Option<&'a SessionVoiceStore>,
    state: Option<&'a SessionStateStore>,
    configuration: VoxConfiguration,
    restriction: Option<ModeRestriction>,
}

impl<'a> HookEngine<'a> {
    const NOTICE_SPEED: f64 = 0.93;
    const NOTICE_VOLUME: f64 = 0.85;

    pub fn new(session_voices: Option<&'a SessionVoiceStore>) -> Self {
        HookEngine {
            session_voices,
            state: None,
            configuration: VoxConfiguration::default(),
            restriction: None,
        }
    }

    /// 방해금지·마이크 때문에 유효 모드가 올라갔으면 모드 지침에 이유를 붙인다.
    pub fn with_dnd_raised(self, raised: bool) -> Self {
        self.with_restriction(raised.then_some(ModeRestriction::DoNotDisturb))
    }

    pub fn with_restriction(mut self, restriction: Option<ModeRestriction>) -> Self {
        self.restriction = restriction;
        self
    }

    /// 유효 모드별 행동 규칙 한 줄. 에이전트가 말투와 침묵을 스스로 맞추게 한다.
    pub fn mode_guidance(
        configuration: &VoxConfiguration,
        restriction: Option<ModeRestriction>,
    ) -> String {
        let mut guidance = Self::base_guidance(configuration, restriction);
        if configuration.english && !configuration.muted {
            let level = match configuration.english_level.as_str() {
                "A2" => "A2, simple words and short clauses",
                "B2" => "B2, natural professional language",
                _ => "B1, everyday words and short sentences",
            };
            guidance.push_str(&format!(
                " English listening mode: speak English ({level}) even for Korean prompts."
            ));
            if configuration.english_terms {
                guidance
                    .push_str(" Explain one relevant technical term in plain English when useful.");
            }
            if configuration.english_bilingual {
                guidance.push_str(" For main companion briefings except decisions, send one text with English on line 1 and its Korean translation on line 2. No labels.");
            }
        }
        guidance
    }

    fn briefing_guidance(&self, context: &mut String, resume: bool) {
        use crate::configuration::VoxMode;
        let config = &self.configuration;
        if !matches!(config.mode, VoxMode::Normal | VoxMode::Verbose) || !config.companion_enabled {
            return;
        }
        match config.briefing_style.as_str() {
            "explain" => {
                context.push_str(" Final: explain why the change works and how to verify it.")
            }
            "learn" => context.push_str(
                " Final: teach one underlying concept using this task and a concrete check.",
            ),
            "review" => context.push_str(" Final: identify the main risk and how to test it."),
            _ => {}
        }
        if resume && config.briefing_resume {
            context.push_str(" After compaction, if continuing this task, first use phase=resume once for verified progress and next step. Skip unrelated tasks.");
        } else if config.briefing_start {
            context.push_str(if config.briefing_start_always {
                " Every user prompt, even simple ones: call speak once with phase=start before other tools or answering. State the goal and any constraint."
            } else {
                " Complex tasks: phase=start with goal + constraint."
            });
        }
        if config.english {
            context.push_str(" Match emotion to context. Use a friendly, energetic tone for routine updates, calm or concerned for serious news.");
        }
        if config.progress_interval_seconds > 0 {
            context.push_str(&format!(
                " phase=progress for milestones or blockers only ({}s min).",
                config.progress_interval_seconds
            ));
        }
    }

    fn base_guidance(
        configuration: &VoxConfiguration,
        restriction: Option<ModeRestriction>,
    ) -> String {
        use crate::configuration::VoxMode;
        if configuration.muted {
            return "vox muted: do not call speak.".to_string();
        }
        let decision = "Needs a user decision? pass intent=decision.";
        let mode = match configuration.mode {
            VoxMode::Normal | VoxMode::Verbose => return decision.to_string(),
            VoxMode::Focus => "Mode focus: one sentence.".to_string(),
            VoxMode::Quiet => {
                format!(
                    "Mode quiet{}: one short sentence, or silence.",
                    restriction
                        .map(|reason| reason.guidance_tag())
                        .unwrap_or("")
                )
            }
            VoxMode::Night => "Mode night: speak only with intent=decision.".to_string(),
        };
        format!("{decision} {mode}")
    }

    /// 세션 상태(턴 시작 시각, 프로젝트 레이블)를 추적해 긴 턴 알림과 레이블을 켠다.
    pub fn with_state(
        mut self,
        state: &'a SessionStateStore,
        configuration: VoxConfiguration,
    ) -> Self {
        self.state = Some(state);
        self.configuration = configuration;
        self
    }

    fn is_muted(&self, session_id: &str) -> bool {
        self.configuration.muted
            || self
                .configuration
                .muted_sessions
                .iter()
                .any(|id| id == session_id)
    }

    pub fn handle(&self, event: &HookEvent, source: HostSource) -> HookResult {
        self.handle_at(event, source, now_seconds())
    }

    pub fn handle_at(&self, event: &HookEvent, source: HostSource, now: u64) -> HookResult {
        let (notice, action) = self.notice_for(event, source, now);
        if action == BriefingAction::Remind {
            return HookResult {
                stdout: Self::reminder_output(event, source),
                submitted: false,
                delivery_error: None,
                notice: None,
                control: None,
            };
        }
        match event.name {
            HookEventName::SessionStart
            | HookEventName::UserPromptSubmit
            | HookEventName::SubagentStart => {
                // Grok은 허용한 UserPromptSubmit의 stdout을 버린다. 컨텍스트를 늘리지 않고 끊기만 한다.
                // SessionStart는 systemMessage만 읽으므로 브리핑 문단을 넣지 않는다.
                if source == HostSource::Grok && !matches!(event.name, HookEventName::SubagentStart)
                {
                    let control =
                        matches!(event.name, HookEventName::UserPromptSubmit).then(|| {
                            crate::daemon_control::Control::SkipSession(event.session_id.clone())
                        });
                    return HookResult {
                        stdout: HookAdapter::success_output(),
                        submitted: false,
                        delivery_error: None,
                        notice,
                        control,
                    };
                }
                // UserPromptSubmit은 VoiceCatalog가 세션 보이스를 쓰지 않으므로 슬롯을 점유하지 않는다.
                // 서브에이전트나 음소거된 세션도 세션 로테이션 슬롯을 차지하지 않는다.
                let muted = self.is_muted(&event.session_id);
                let session_voice = if matches!(event.name, HookEventName::SessionStart) && !muted {
                    self.configuration.fixed_companion_voice().or_else(|| {
                        self.session_voices
                            .and_then(|store| store.claim(&event.session_id).ok())
                    })
                } else {
                    None
                };
                let mut context = if muted {
                    "vox muted: do not call speak.".to_owned()
                } else {
                    VoiceCatalog::context_with_voices(
                        event,
                        source,
                        session_voice.as_deref(),
                        &self.configuration.category_voices,
                    )
                };
                if !muted && event.name != HookEventName::SubagentStart {
                    if matches!(source, HostSource::Claude | HostSource::Codex) {
                        self.briefing_guidance(&mut context, action == BriefingAction::Resume);
                    }
                    context.push(' ');
                    context.push_str(&Self::mode_guidance(&self.configuration, self.restriction));
                }
                let stdout = HookAdapter::context_output(&context, event, source);
                let control = matches!(event.name, HookEventName::UserPromptSubmit)
                    .then(|| crate::daemon_control::Control::SkipSession(event.session_id.clone()));
                HookResult {
                    stdout,
                    submitted: false,
                    delivery_error: None,
                    notice,
                    control,
                }
            }
            _ => {
                // Codex Interrupt와 Grok StopCancelled(user_interrupt)만 그 세션 브리핑을 끊는다.
                // 다른 취소 사유는 결정 대기를 자르지 않고, 여기서 말도 하지 않는다.
                let skip = matches!(event.name, HookEventName::Interrupt)
                    || (event.name == HookEventName::StopCancelled
                        && event.subtype.as_deref() == Some("user_interrupt"));
                let control = skip
                    .then(|| crate::daemon_control::Control::SkipSession(event.session_id.clone()));
                HookResult {
                    stdout: HookAdapter::success_output(),
                    submitted: false,
                    delivery_error: None,
                    notice,
                    control,
                }
            }
        }
    }

    const REMINDER: &'static str = "vox: this turn ended without the spoken briefing. Call speak once now \
(what changed, then the next action), then stop. If there is truly nothing new, stop without speaking.";

    /// Claude는 오류 표시 없는 Stop 피드백(additionalContext), Codex는 `decision: block`으로 턴을 잇는다.
    fn reminder_output(event: &HookEvent, source: HostSource) -> Vec<u8> {
        match source {
            HostSource::Codex => serde_json::to_vec(
                &serde_json::json!({"decision": "block", "reason": Self::REMINDER}),
            )
            .expect("reminder output always serializes"),
            _ => HookAdapter::context_output(Self::REMINDER, event, source),
        }
    }

    /// 침묵을 허용하는 모드(quiet·night·음소거)에서는 되돌리지 않는다. 되돌린 뒤의 Stop도 마찬가지다.
    fn reminder_applies(&self, event: &HookEvent) -> bool {
        use crate::configuration::VoxMode;
        self.configuration.briefing_reminder
            && self.configuration.companion_enabled
            && !self.is_muted(&event.session_id)
            && !event.stop_hook_active
            && matches!(
                self.configuration.mode,
                VoxMode::Normal | VoxMode::Verbose | VoxMode::Focus
            )
    }

    /// 같은 종류 알림 사이에 두는 최소 간격(초). 잦을 수 있는 이벤트에만 둔다.
    fn cooldown_seconds(name: HookEventName) -> Option<u64> {
        match name {
            HookEventName::Notification => Some(300),
            // 서브에이전트를 여럿 띄우면 압축이 몇 초 간격으로 거듭된다.
            HookEventName::PreCompact | HookEventName::PostCompact => Some(120),
            HookEventName::PermissionDenied
            | HookEventName::TeammateIdle
            | HookEventName::TaskCompleted => Some(120),
            _ => None,
        }
    }

    /// 고정 알림 문구. 영어 듣기 모드면 영어, 아니면 한국어.
    fn pick(&self, ko: &str, en: &str) -> String {
        (if self.configuration.english { en } else { ko }).to_string()
    }

    fn failure_text(&self, error_type: Option<&str>) -> String {
        match error_type {
            Some("rate_limit" | "overloaded") => self.pick(
                "사용 한도나 서버 과부하로 작업이 멈췄습니다.",
                "Stopped: usage limit or server overload.",
            ),
            Some(
                "authentication_failed"
                | "oauth_org_not_allowed"
                | "account_on_hold"
                | "billing_error",
            ) => self.pick(
                "계정 문제로 작업이 멈췄습니다.",
                "Stopped: account problem.",
            ),
            _ => self.pick("API 오류로 작업이 멈췄습니다.", "Stopped: API error."),
        }
    }

    /// 알림 종류별 효과음. 일반 브리핑·압축 시작·팀원 대기에는 없다.
    pub fn cue_for(name: HookEventName) -> Option<crate::earcon::Earcon> {
        use crate::earcon::Earcon;
        match name {
            HookEventName::PermissionRequest
            | HookEventName::Notification
            | HookEventName::Elicitation
            | HookEventName::PermissionDenied => Some(Earcon::Attention),
            HookEventName::StopFailure => Some(Earcon::Failure),
            HookEventName::Stop | HookEventName::TaskCompleted | HookEventName::PostCompact => {
                Some(Earcon::Done)
            }
            _ => None,
        }
    }

    /// 세션 상태를 갱신하고, 이 이벤트가 알림을 내야 하면 요청을 만든다.
    /// 두 번째 값이 참이면 알림 대신 Stop을 되돌려 브리핑을 요청한다(이때 턴은 닫지 않는다).
    fn notice_for(
        &self,
        event: &HookEvent,
        source: HostSource,
        now: u64,
    ) -> (Option<SpeechRequest>, BriefingAction) {
        // 자동 승인 모드에서는 분류기 판정 전에 PermissionRequest가 돌아 실제 대화상자가 아니다.
        // 그 모드에서 사용자에게 정말 뜬 대화상자는 Notification `permission_prompt`로 알 수 있다.
        let auto_approving = matches!(
            event.permission_mode.as_deref(),
            Some("auto" | "bypassPermissions" | "dontAsk")
        );
        let prompt_shown = auto_approving
            && source != HostSource::Codex
            && source != HostSource::Grok
            && event.name == HookEventName::Notification
            && event.subtype.as_deref() == Some("permission_prompt");
        let shown;
        let event = if prompt_shown {
            shown = HookEvent {
                name: HookEventName::PermissionRequest,
                ..event.clone()
            };
            &shown
        } else {
            event
        };
        let remindable = self.reminder_applies(event);
        let background_completed = event.name == HookEventName::Notification
            && event.subtype.as_deref() == Some("agent_completed");
        // 알림을 내는 이벤트인지 먼저 정한다(쿨다운은 실제로 말할 때만 소모한다).
        let wants_notice = match event.name {
            HookEventName::Notification => {
                matches!(
                    event.subtype.as_deref(),
                    Some("idle_prompt" | "agent_needs_input" | "agent_completed")
                )
            }
            HookEventName::TeammateIdle | HookEventName::TaskCompleted => {
                self.configuration.team_notices
            }
            // 수동 `/compact`는 사용자가 직접 한 것이라 알리지 않는다.
            HookEventName::PreCompact | HookEventName::PostCompact => {
                event.subtype.as_deref() == Some("auto")
            }
            // Codex runs this hook before other hooks and automatic review decide; it does not prove a person is waiting.
            HookEventName::PermissionRequest => {
                source != HostSource::Codex
                    && (source != HostSource::Gemini
                        || event.subtype.as_deref() == Some("ToolPermission"))
                    && (prompt_shown || !auto_approving)
            }
            HookEventName::Stop
            | HookEventName::StopFailure
            | HookEventName::Elicitation
            | HookEventName::PermissionDenied => true,
            _ => false,
        };
        let cooldown = Self::cooldown_seconds(event.name).filter(|_| wants_notice);

        let tracked = self.state.and_then(|state| {
            let project = event.cwd.as_deref().and_then(project_label);
            let threshold = self.configuration.long_turn_seconds;
            state
                .update(now, |states| {
                    if event.name == HookEventName::SessionEnd {
                        states.remove(&event.session_id);
                        return (None, None, false, BriefingAction::None);
                    }
                    states.touch(&event.session_id, project, now);
                    let mut long_turn_elapsed = None;
                    let long_silent = |(elapsed, spoken): &(u64, bool)| {
                        !spoken && threshold > 0 && *elapsed >= threshold
                    };
                    if event.name == HookEventName::Stop
                        && remindable
                        && states
                            .peek_turn(&event.session_id, now)
                            .is_some_and(|turn| long_silent(&turn))
                    {
                        return (None, None, true, BriefingAction::Remind);
                    }
                    let mut action = BriefingAction::None;
                    match event.name {
                        HookEventName::UserPromptSubmit => {
                            if states.take_resume(&event.session_id) {
                                action = BriefingAction::Resume;
                            }
                            states.begin_turn(&event.session_id, now)
                        }
                        HookEventName::Stop => {
                            long_turn_elapsed = states
                                .finish_turn(&event.session_id, now)
                                .filter(long_silent)
                                .map(|(elapsed, _)| elapsed);
                        }
                        HookEventName::PostCompact
                            if wants_notice
                                && self.configuration.briefing_resume
                                && !self.is_muted(&event.session_id)
                                && matches!(source, HostSource::Claude | HostSource::Codex) =>
                        {
                            states.set_resume(&event.session_id);
                        }
                        // 실패하거나 중단한 턴은 이후 Stop의 완료 알림 대상에서 뺀다.
                        HookEventName::StopFailure | HookEventName::Interrupt => {
                            states.take_resume(&event.session_id);
                            states.finish_turn(&event.session_id, now);
                        }
                        _ => {}
                    }
                    // Codex 서브에이전트는 부모 기록을 압축한 채로 시작하므로 사용자 프롬프트가 없던 세션의 압축은 알리지 않는다.
                    let compaction = matches!(
                        event.name,
                        HookEventName::PreCompact | HookEventName::PostCompact
                    );
                    let prompted = states
                        .sessions
                        .get(&event.session_id)
                        .is_some_and(|entry| entry.prompted);
                    let allowed = (!compaction || prompted)
                        && cooldown
                            .map(|seconds| {
                                // 입력 대기 알림이 최근에 나갔다고 백그라운드 완료까지 가리지 않게 따로 센다.
                                let kind = if background_completed {
                                    "Notification:agent_completed"
                                } else {
                                    event.name.as_str()
                                };
                                states.allow_notice(&event.session_id, kind, now, seconds)
                            })
                            .unwrap_or(true);
                    let label = self
                        .configuration
                        .session_label
                        .then(|| states.label_for(&event.session_id, now));
                    (long_turn_elapsed, label.flatten(), allowed, action)
                })
                .ok()
        });
        // 상태 저장소를 쓸 수 없으면 쿨다운이 필요한 알림은 조용히 건너뛴다.
        let (long_turn_elapsed, label, allowed, action) =
            tracked.unwrap_or((None, None, cooldown.is_none(), BriefingAction::None));
        if action != BriefingAction::None || !wants_notice || !allowed {
            return (None, action);
        }

        let (body, emotion) = match event.name {
            HookEventName::PermissionRequest => (
                self.pick(
                    "권한 승인을 기다리고 있습니다.",
                    "Waiting for your permission.",
                ),
                SpeechEmotion::Urgent,
            ),
            HookEventName::Stop => {
                let Some(elapsed) = long_turn_elapsed else {
                    return (None, action);
                };
                let minutes = ((elapsed + 30) / 60).max(1);
                let body = if self.configuration.english {
                    format!(
                        "That task took {minutes} minute{} and is done.",
                        if minutes == 1 { "" } else { "s" }
                    )
                } else {
                    format!("{minutes}분 걸린 작업이 끝났습니다.")
                };
                (body, SpeechEmotion::Neutral)
            }
            HookEventName::StopFailure => (
                self.failure_text(event.subtype.as_deref()),
                SpeechEmotion::Concerned,
            ),
            HookEventName::Notification if background_completed => (
                self.pick(
                    "백그라운드 작업이 끝났거나 멈췄습니다.",
                    "Background task finished or stopped.",
                ),
                SpeechEmotion::Neutral,
            ),
            HookEventName::Notification => (
                self.pick("입력을 기다리고 있습니다.", "Waiting for your input."),
                SpeechEmotion::Neutral,
            ),
            HookEventName::Elicitation => (
                self.pick("추가 입력이 필요합니다.", "More input is needed."),
                SpeechEmotion::Urgent,
            ),
            HookEventName::PermissionDenied => (
                self.pick(
                    "자동 모드가 도구 호출을 거부했습니다.",
                    "Auto mode denied a tool call.",
                ),
                SpeechEmotion::Concerned,
            ),
            HookEventName::TeammateIdle => (
                self.pick("팀원이 대기 중입니다.", "A teammate is idle."),
                SpeechEmotion::Neutral,
            ),
            HookEventName::TaskCompleted => (
                self.pick("작업 항목이 하나 끝났습니다.", "A task item is done."),
                SpeechEmotion::Neutral,
            ),
            HookEventName::PreCompact => (
                self.pick("컨텍스트를 정리하고 있습니다.", "Compacting the context."),
                SpeechEmotion::Neutral,
            ),
            // 압축이 끝나면 말 대신 완료음만 낸다.
            HookEventName::PostCompact => (String::new(), SpeechEmotion::Neutral),
            _ => return (None, action),
        };
        let text = match label {
            Some(label) if !body.is_empty() => format!("{label}. {body}"),
            _ => body,
        };
        let voice = self
            .configuration
            .fixed_companion_voice()
            .or_else(|| {
                (!self.is_muted(&event.session_id))
                    .then(|| {
                        self.session_voices
                            .and_then(|store| store.claim(&event.session_id).ok())
                    })
                    .flatten()
            })
            .unwrap_or_else(|| "announcer".to_string());
        let voice = if self.configuration.english {
            VoiceCatalog::english_companion_voice(&self.configuration.english_voice, &voice)
                .to_owned()
        } else {
            voice
        };
        let notice = SpeechRequest {
            envelope: SpeechEnvelope {
                v: 1,
                text,
                voice,
                speed: Self::NOTICE_SPEED,
                volume: Self::NOTICE_VOLUME,
            },
            priority: SpeechPriority::Main,
            lane: SpeechLane::Work,
            emotion,
            tone: None,
            agent_type: None,
            decision: false,
            cue: Self::cue_for(event.name),
            replayed: false,
            // 데몬이 세션별 음소거를 판정한다.
            session: Some(event.session_id.clone()),
        };
        (Some(notice), action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hook_event::HookEventName;

    fn korean_config() -> VoxConfiguration {
        VoxConfiguration {
            english: false,
            companion_voice: None,
            ..VoxConfiguration::default()
        }
    }

    fn event(
        name: HookEventName,
        session_id: &str,
        turn_id: Option<&str>,
        agent_type: Option<&str>,
        last_assistant_message: Option<&str>,
    ) -> HookEvent {
        HookEvent {
            name,
            session_id: session_id.to_string(),
            turn_id: turn_id.map(|s| s.to_string()),
            agent_type: agent_type.map(|s| s.to_string()),
            last_assistant_message: last_assistant_message.map(|s| s.to_string()),
            cwd: None,
            subtype: None,
            stop_hook_active: false,
            permission_mode: None,
        }
    }

    #[test]
    fn prompt_submit_asks_to_skip_the_sessions_stale_briefing() {
        use crate::daemon_control::Control;
        let engine = HookEngine::new(None);
        let submit = engine.handle(
            &event(
                HookEventName::UserPromptSubmit,
                "alpha",
                Some("t"),
                None,
                None,
            ),
            HostSource::Claude,
        );
        assert_eq!(
            submit.control,
            Some(Control::SkipSession("alpha".to_string()))
        );
        let start = engine.handle(
            &event(HookEventName::SessionStart, "alpha", None, None, None),
            HostSource::Claude,
        );
        assert_eq!(start.control, None);
    }

    #[test]
    fn codex_interrupt_cuts_the_sessions_briefing_silently() {
        use crate::daemon_control::Control;
        let result = HookEngine::new(None).handle(
            &event(HookEventName::Interrupt, "alpha", Some("t"), None, None),
            HostSource::Codex,
        );
        assert_eq!(
            result.control,
            Some(Control::SkipSession("alpha".to_string()))
        );
        assert!(result.notice.is_none());
        assert_eq!(result.stdout, b"{}");
    }

    #[test]
    fn grok_prompt_skips_without_lengthening_context_and_stop_cancelled_only_cuts_user_interrupts()
    {
        use crate::daemon_control::Control;
        let engine = HookEngine::new(None);
        let prompt = engine.handle(
            &event(
                HookEventName::UserPromptSubmit,
                "alpha",
                Some("t"),
                None,
                None,
            ),
            HostSource::Grok,
        );
        assert_eq!(
            prompt.control,
            Some(Control::SkipSession("alpha".to_string()))
        );
        assert_eq!(prompt.stdout, b"{}");
        assert!(prompt.notice.is_none());
        let start = engine.handle(
            &event(HookEventName::SessionStart, "alpha", None, None, None),
            HostSource::Grok,
        );
        assert_eq!(start.stdout, b"{}");
        assert!(start.control.is_none());

        let mut cancelled = event(HookEventName::StopCancelled, "alpha", None, None, None);
        cancelled.subtype = Some("user_interrupt".to_string());
        let cut = engine.handle(&cancelled, HostSource::Grok);
        assert_eq!(cut.control, Some(Control::SkipSession("alpha".to_string())));
        assert!(cut.notice.is_none());

        cancelled.subtype = Some("permission_rejected".to_string());
        let kept = engine.handle(&cancelled, HostSource::Grok);
        assert!(kept.control.is_none());
        assert!(kept.notice.is_none());
    }

    #[test]
    fn grok_stop_reminder_uses_additional_context_not_a_block() {
        let dir = state_dir("grok-reminder");
        let state = SessionStateStore::new(dir.join("state.json"));
        let configuration = VoxConfiguration {
            briefing_reminder: true,
            ..VoxConfiguration::default()
        };
        let engine = engine_with(&state, configuration);
        engine.handle_at(
            &event_in(HookEventName::UserPromptSubmit, "s", "/w/p"),
            HostSource::Grok,
            0,
        );
        let stop = engine.handle_at(
            &event_in(HookEventName::Stop, "s", "/w/p"),
            HostSource::Grok,
            120,
        );
        let output: serde_json::Value = serde_json::from_slice(&stop.stdout).unwrap();
        assert!(output.get("decision").is_none());
        assert!(output["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .contains("speak"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn permission_prompt_notification_is_not_a_notice() {
        let dir = state_dir("permission-prompt");
        let state = SessionStateStore::new(dir.join("state.json"));
        let engine = engine_with(&state, korean_config());
        let mut idle = event(HookEventName::Notification, "s", None, None, None);
        idle.subtype = Some("permission_prompt".to_string());
        assert!(engine.handle(&idle, HostSource::Grok).notice.is_none());
        idle.subtype = Some("idle_prompt".to_string());
        assert_eq!(
            engine
                .handle(&idle, HostSource::Grok)
                .notice
                .unwrap()
                .envelope
                .text,
            "입력을 기다리고 있습니다."
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn subagent_context_uses_assigned_voice() {
        let event = event(
            HookEventName::SubagentStart,
            "s",
            Some("t"),
            Some("planner"),
            None,
        );
        let result = HookEngine::new(None).handle(&event, HostSource::Claude);
        let text = String::from_utf8(result.stdout).unwrap();
        assert!(text.contains("announcer_male"));
        assert!(text.contains("subagent"));
        assert!(text.contains("mcp__vox__speak") || text.contains("speak"));
        assert!(!result.submitted);
        assert!(result.delivery_error.is_none());
    }

    #[test]
    fn session_start_uses_host_agent_type_when_present() {
        let event = event(
            HookEventName::SessionStart,
            "s",
            None,
            Some("Explore"),
            None,
        );
        let result = HookEngine::new(None).handle(&event, HostSource::Claude);
        let text = String::from_utf8(result.stdout).unwrap();
        assert!(text.contains("calm_female"));
        assert!(text.contains("제인"));
        assert!(!result.submitted);
    }

    #[test]
    fn session_voices_rotate_and_subagents_do_not_take_a_slot() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionVoiceStore::new(dir.path().join("voices.json"));
        let state = SessionStateStore::new(dir.path().join("state.json"));
        let engine = HookEngine::new(Some(&store)).with_state(&state, korean_config());

        let text = |result: HookResult| String::from_utf8(result.stdout).unwrap();

        let first = engine.handle(
            &event(HookEventName::SessionStart, "alpha", None, None, None),
            HostSource::Claude,
        );
        let second = engine.handle(
            &event(HookEventName::SessionStart, "beta", None, None, None),
            HostSource::Claude,
        );
        let again = engine.handle(
            &event(
                HookEventName::UserPromptSubmit,
                "alpha",
                Some("t"),
                None,
                None,
            ),
            HostSource::Claude,
        );
        let subagent = engine.handle(
            &event(
                HookEventName::SubagentStart,
                "child",
                None,
                Some("planner"),
                None,
            ),
            HostSource::Claude,
        );

        assert!(text(first).contains("announcer (연아)"));
        assert!(text(second).contains("warm_female (소희)"));
        // 프롬프트마다 들어가는 줄은 목소리를 다시 적지 않는다(서버가 세션 목소리를 쓴다).
        assert!(text(again).contains("session=alpha"));
        let subagent_text = text(subagent);
        assert!(subagent_text.contains("announcer_male"));
        // 세션 음소거를 적용할 수 있게 ID는 넘기되, 역할 목소리는 순환 슬롯을 쓰지 않는다.
        assert!(subagent_text.contains("session=child"));
        assert_eq!(store.claim("gamma").unwrap(), "bright_female");
    }

    #[test]
    fn session_start_defaults_to_main_voice_without_agent_type() {
        let event = event(HookEventName::SessionStart, "s", None, None, None);
        let result = HookEngine::new(None).handle(&event, HostSource::Claude);
        assert!(String::from_utf8(result.stdout)
            .unwrap()
            .contains("announcer"));
    }

    #[test]
    fn stop_does_not_submit_even_with_legacy_envelope() {
        let event = event(
            HookEventName::Stop,
            "s",
            None,
            None,
            Some("<!-- chorus:speak {\"v\":1,\"text\":\"nope\",\"voice\":\"F1\",\"speed\":0.93,\"volume\":0.85} -->"),
        );
        let result = HookEngine::new(None).handle(&event, HostSource::Claude);
        assert!(!result.submitted);
        assert_eq!(String::from_utf8(result.stdout).unwrap(), "{}");
        assert!(result.delivery_error.is_none());
    }

    #[test]
    fn subagent_stop_does_not_submit_even_with_legacy_envelope() {
        let event = event(
            HookEventName::SubagentStop,
            "s",
            Some("t"),
            Some("planner"),
            Some("<!-- chorus:speak {\"v\":1,\"text\":\"nope\",\"voice\":\"M1\",\"speed\":1.1,\"volume\":0.85} -->"),
        );
        let result = HookEngine::new(None).handle(&event, HostSource::Claude);
        assert!(!result.submitted);
        assert_eq!(String::from_utf8(result.stdout).unwrap(), "{}");
        assert!(result.delivery_error.is_none());
    }

    #[test]
    fn stop_without_message_is_successful_no_op() {
        let event = event(HookEventName::Stop, "s", None, None, Some("visible only"));
        let result = HookEngine::new(None).handle(&event, HostSource::Claude);
        assert!(!result.submitted);
        assert!(result.delivery_error.is_none());
        assert_eq!(String::from_utf8(result.stdout).unwrap(), "{}");
    }

    fn event_in(name: HookEventName, session_id: &str, cwd: &str) -> HookEvent {
        HookEvent {
            cwd: Some(cwd.to_string()),
            ..event(name, session_id, None, None, None)
        }
    }

    fn state_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("vox-engine-{}-{tag}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        dir
    }

    #[test]
    fn fixed_companion_voice_skips_rotation_for_briefings_and_notices() {
        let dir = tempfile::tempdir().unwrap();
        let voices = SessionVoiceStore::new(dir.path().join("voices.json"));
        let state = SessionStateStore::new(dir.path().join("state.json"));
        let configuration = VoxConfiguration {
            companion_voice: Some("calm_female".to_string()),
            ..korean_config()
        };
        let engine = HookEngine::new(Some(&voices)).with_state(&state, configuration);

        for session in ["alpha", "beta"] {
            let result = engine.handle(
                &event(HookEventName::SessionStart, session, None, None, None),
                HostSource::Claude,
            );
            assert!(String::from_utf8(result.stdout)
                .unwrap()
                .contains("calm_female (제인)"));
        }
        let notice = engine.handle_at(
            &event_in(HookEventName::PermissionRequest, "gamma", "/w/vox"),
            HostSource::Claude,
            100,
        );
        assert_eq!(notice.notice.expect("알림").envelope.voice, "calm_female");
        assert_eq!(
            voices.claim("delta").unwrap(),
            "announcer",
            "고정 목소리는 순환 슬롯을 쓰지 않는다"
        );
    }

    #[test]
    fn permission_request_emits_work_lane_notice_with_session_voice() {
        let dir = state_dir("permission");
        let voices = SessionVoiceStore::new(dir.join("voices.json"));
        let expected_voice = voices.claim("s1").unwrap();
        let state = SessionStateStore::new(dir.join("state.json"));
        let engine = HookEngine::new(Some(&voices)).with_state(&state, korean_config());

        let result = engine.handle_at(
            &event_in(HookEventName::PermissionRequest, "s1", "/w/vox"),
            HostSource::Claude,
            100,
        );

        assert_eq!(result.stdout, b"{}");
        let notice = result.notice.expect("권한 요청은 알림을 낸다");
        assert_eq!(notice.envelope.text, "권한 승인을 기다리고 있습니다.");
        assert_eq!(notice.envelope.voice, expected_voice);
        assert_eq!(notice.lane, SpeechLane::Work);
        assert_eq!(notice.priority, SpeechPriority::Main);
        assert!(notice.envelope.validate().is_ok());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn permission_request_still_notifies_without_state_store() {
        let result = HookEngine::new(None).handle_at(
            &event(HookEventName::PermissionRequest, "s", None, None, None),
            HostSource::Claude,
            0,
        );
        assert_eq!(result.notice.unwrap().envelope.voice, "announcer");
    }

    #[test]
    fn long_turn_without_speech_notifies_on_stop() {
        let dir = state_dir("long");
        let state = SessionStateStore::new(dir.join("state.json"));
        let engine = HookEngine::new(None).with_state(&state, korean_config());

        let start = engine.handle_at(
            &event_in(HookEventName::UserPromptSubmit, "s", "/w/vox"),
            HostSource::Claude,
            1000,
        );
        assert!(start.notice.is_none());
        let stop = engine.handle_at(
            &event_in(HookEventName::Stop, "s", "/w/vox"),
            HostSource::Claude,
            1000 + 150,
        );

        assert_eq!(stop.stdout, b"{}");
        assert_eq!(
            stop.notice.unwrap().envelope.text,
            "3분 걸린 작업이 끝났습니다."
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn short_spoken_or_disabled_turns_stay_silent() {
        let dir = state_dir("silent");
        let state = SessionStateStore::new(dir.join("state.json"));
        let engine = HookEngine::new(None).with_state(&state, VoxConfiguration::default());
        let stop = |at: u64| {
            engine.handle_at(
                &event_in(HookEventName::Stop, "s", "/w/p"),
                HostSource::Claude,
                at,
            )
        };
        let start = |at: u64| {
            engine.handle_at(
                &event_in(HookEventName::UserPromptSubmit, "s", "/w/p"),
                HostSource::Claude,
                at,
            )
        };

        start(0);
        assert!(stop(59).notice.is_none(), "임계값 미만");

        start(100);
        state.update(100, |states| states.mark_spoken("s")).unwrap();
        assert!(stop(400).notice.is_none(), "에이전트가 이미 말함");

        start(500);
        assert!(stop(560).notice.is_some(), "정확히 임계값이면 알림");

        let disabled = VoxConfiguration {
            long_turn_seconds: 0,
            ..VoxConfiguration::default()
        };
        let off_engine = HookEngine::new(None).with_state(&state, disabled);
        off_engine.handle_at(
            &event_in(HookEventName::UserPromptSubmit, "s", "/w/p"),
            HostSource::Claude,
            600,
        );
        let off_stop = off_engine.handle_at(
            &event_in(HookEventName::Stop, "s", "/w/p"),
            HostSource::Claude,
            9000,
        );
        assert!(off_stop.notice.is_none(), "0이면 끈다");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn briefing_reminder_sends_a_long_silent_turn_back_once_then_falls_back_to_the_notice() {
        let dir = state_dir("reminder");
        let state = SessionStateStore::new(dir.join("state.json"));
        let configuration = VoxConfiguration {
            briefing_reminder: true,
            ..korean_config()
        };
        let engine = engine_with(&state, configuration);
        let stop = |active: bool, at: u64, source: HostSource| {
            let event = HookEvent {
                stop_hook_active: active,
                ..event_in(HookEventName::Stop, "s", "/w/p")
            };
            engine.handle_at(&event, source, at)
        };
        let begin = |at: u64| {
            engine.handle_at(
                &event_in(HookEventName::UserPromptSubmit, "s", "/w/p"),
                HostSource::Claude,
                at,
            )
        };

        begin(0);
        let first = stop(false, 100, HostSource::Claude);
        assert!(first.notice.is_none());
        let output: serde_json::Value = serde_json::from_slice(&first.stdout).unwrap();
        assert_eq!(output["hookSpecificOutput"]["hookEventName"], "Stop");
        assert!(output["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .contains("speak"));
        let second = stop(true, 130, HostSource::Claude);
        assert_eq!(second.stdout, b"{}");
        assert_eq!(
            second.notice.unwrap().envelope.text,
            "2분 걸린 작업이 끝났습니다.",
            "되돌린 뒤에도 말없으면 완료 알림"
        );

        begin(200);
        let codex: serde_json::Value =
            serde_json::from_slice(&stop(false, 300, HostSource::Codex).stdout).unwrap();
        assert_eq!(codex["decision"], "block");
        assert!(codex["reason"].as_str().unwrap().contains("speak"));

        begin(400);
        state.update(400, |states| states.mark_spoken("s")).unwrap();
        let spoken = stop(false, 500, HostSource::Claude);
        assert_eq!(spoken.stdout, b"{}");
        assert!(spoken.notice.is_none());

        begin(600);
        assert_eq!(
            stop(false, 620, HostSource::Claude).stdout,
            b"{}",
            "짧은 턴은 되돌리지 않는다"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn briefing_reminder_respects_silence_modes_and_its_default() {
        use crate::configuration::VoxMode;
        let dir = state_dir("reminder-modes");
        let state = SessionStateStore::new(dir.join("state.json"));
        let on = |mode, muted| VoxConfiguration {
            briefing_reminder: true,
            mode,
            muted,
            ..VoxConfiguration::default()
        };
        for configuration in [
            on(VoxMode::Quiet, false),
            on(VoxMode::Night, false),
            on(VoxMode::Normal, true),
            VoxConfiguration::default(),
        ] {
            let engine = engine_with(&state, configuration);
            engine.handle_at(
                &event_in(HookEventName::UserPromptSubmit, "s", "/w/p"),
                HostSource::Claude,
                0,
            );
            let stop = engine.handle_at(
                &event_in(HookEventName::Stop, "s", "/w/p"),
                HostSource::Claude,
                100,
            );
            assert_eq!(stop.stdout, b"{}");
            assert!(stop.notice.is_some(), "기존 완료 알림 그대로");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn notice_gets_project_label_only_when_another_project_is_active() {
        let dir = state_dir("label");
        let state = SessionStateStore::new(dir.join("state.json"));
        let engine = HookEngine::new(None).with_state(&state, korean_config());

        let alone = engine.handle_at(
            &event_in(HookEventName::PermissionRequest, "a", "/w/vox"),
            HostSource::Claude,
            10,
        );
        assert_eq!(
            alone.notice.unwrap().envelope.text,
            "권한 승인을 기다리고 있습니다."
        );

        engine.handle_at(
            &event_in(HookEventName::SessionStart, "b", "/w/richell"),
            HostSource::Claude,
            20,
        );
        let both = engine.handle_at(
            &event_in(HookEventName::PermissionRequest, "a", "/w/vox"),
            HostSource::Claude,
            30,
        );
        assert_eq!(
            both.notice.unwrap().envelope.text,
            "vox. 권한 승인을 기다리고 있습니다."
        );

        let off = VoxConfiguration {
            session_label: false,
            ..korean_config()
        };
        let engine = HookEngine::new(None).with_state(&state, off);
        let unlabeled = engine.handle_at(
            &event_in(HookEventName::PermissionRequest, "a", "/w/vox"),
            HostSource::Claude,
            40,
        );
        assert_eq!(
            unlabeled.notice.unwrap().envelope.text,
            "권한 승인을 기다리고 있습니다."
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    fn with_subtype(name: HookEventName, subtype: &str) -> HookEvent {
        HookEvent {
            subtype: Some(subtype.to_string()),
            ..event_in(name, "s", "/w/p")
        }
    }

    fn engine_with<'a>(
        state: &'a SessionStateStore,
        configuration: VoxConfiguration,
    ) -> HookEngine<'a> {
        HookEngine::new(None).with_state(state, configuration)
    }

    #[test]
    fn category_voices_setting_changes_the_subagent_role_voice() {
        let dir = state_dir("category-voices");
        let state = SessionStateStore::new(dir.join("state.json"));
        let event = HookEvent {
            agent_type: Some("code-reviewer".to_string()),
            ..event_in(HookEventName::SubagentStart, "s", "/w/p")
        };
        let spoken = |configuration: VoxConfiguration| {
            let result =
                engine_with(&state, configuration).handle_at(&event, HostSource::Claude, 1);
            String::from_utf8(result.stdout).unwrap()
        };

        assert!(spoken(VoxConfiguration::default()).contains("warm_male"));
        let configured = VoxConfiguration {
            category_voices: [("reviewer".to_string(), "calm_female".to_string())].into(),
            ..VoxConfiguration::default()
        };
        let text = spoken(configured);
        assert!(
            text.contains("calm_female") && text.contains("제인") && !text.contains("warm_male"),
            "{text}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn stop_failure_notice_depends_on_error_type_and_ends_the_turn() {
        let dir = state_dir("failure");
        let state = SessionStateStore::new(dir.join("state.json"));
        let engine = engine_with(&state, korean_config());
        let text = |subtype: &str, at: u64| {
            engine
                .handle_at(
                    &with_subtype(HookEventName::StopFailure, subtype),
                    HostSource::Claude,
                    at,
                )
                .notice
                .unwrap()
                .envelope
                .text
        };
        assert_eq!(
            text("rate_limit", 1),
            "사용 한도나 서버 과부하로 작업이 멈췄습니다."
        );
        assert_eq!(text("billing_error", 2), "계정 문제로 작업이 멈췄습니다.");
        assert_eq!(text("unknown", 3), "API 오류로 작업이 멈췄습니다.");

        engine.handle_at(
            &event_in(HookEventName::UserPromptSubmit, "s", "/w/p"),
            HostSource::Claude,
            100,
        );
        engine.handle_at(
            &with_subtype(HookEventName::StopFailure, "server_error"),
            HostSource::Claude,
            400,
        );
        let stop = engine.handle_at(
            &event_in(HookEventName::Stop, "s", "/w/p"),
            HostSource::Claude,
            500,
        );
        assert!(
            stop.notice.is_none(),
            "실패로 끝난 턴을 완료 알림이 다시 말하지 않는다"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn codex_permission_request_does_not_claim_a_user_is_waiting() {
        let engine = HookEngine::new(None);
        for mode in [None, Some("default"), Some("acceptEdits")] {
            let request = HookEvent {
                permission_mode: mode.map(str::to_string),
                ..event_in(HookEventName::PermissionRequest, "s", "/w/p")
            };
            assert!(
                engine
                    .handle_at(&request, HostSource::Codex, 100)
                    .notice
                    .is_none(),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn auto_approving_modes_skip_the_permission_request_notice() {
        let dir = state_dir("permission-auto");
        let state = SessionStateStore::new(dir.join("state.json"));
        let engine = engine_with(&state, VoxConfiguration::default());
        let request = |mode: Option<&str>| HookEvent {
            permission_mode: mode.map(str::to_string),
            ..event_in(HookEventName::PermissionRequest, "s", "/w/p")
        };
        // 자동 모드는 분류기가 판정하기 전에 PermissionRequest 훅을 돌리므로 실제 대화상자가 아니다.
        for mode in ["auto", "bypassPermissions", "dontAsk"] {
            assert!(
                engine
                    .handle_at(&request(Some(mode)), HostSource::Claude, 100)
                    .notice
                    .is_none(),
                "{mode}"
            );
        }
        for mode in [None, Some("default"), Some("acceptEdits"), Some("plan")] {
            assert!(
                engine
                    .handle_at(&request(mode), HostSource::Claude, 100)
                    .notice
                    .is_some(),
                "{mode:?}"
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn auto_mode_permission_prompt_notification_is_the_permission_notice() {
        let dir = state_dir("permission-prompt-auto");
        let state = SessionStateStore::new(dir.join("state.json"));
        let engine = engine_with(&state, korean_config());
        let prompt = |mode: Option<&str>| HookEvent {
            permission_mode: mode.map(str::to_string),
            ..with_subtype(HookEventName::Notification, "permission_prompt")
        };
        let notice = engine
            .handle_at(&prompt(Some("auto")), HostSource::Claude, 100)
            .notice
            .expect("자동 모드의 실제 대화상자");
        assert_eq!(notice.envelope.text, "권한 승인을 기다리고 있습니다.");
        assert_eq!(notice.cue, Some(crate::earcon::Earcon::Attention));
        assert!(
            engine
                .handle_at(&prompt(Some("default")), HostSource::Claude, 2000)
                .notice
                .is_none(),
            "기본 모드는 PermissionRequest가 맡는다"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn notification_notices_only_for_waiting_for_input_types() {
        let dir = state_dir("notification");
        let state = SessionStateStore::new(dir.join("state.json"));
        let engine = engine_with(&state, korean_config());
        let notify = |subtype: &str, at: u64| {
            engine
                .handle_at(
                    &with_subtype(HookEventName::Notification, subtype),
                    HostSource::Claude,
                    at,
                )
                .notice
        };

        assert_eq!(
            notify("idle_prompt", 1000).unwrap().envelope.text,
            "입력을 기다리고 있습니다."
        );
        assert!(
            notify("permission_prompt", 1000).is_none(),
            "권한 요청은 PermissionRequest 훅이 맡는다"
        );
        assert!(
            notify("elicitation_dialog", 1000).is_none(),
            "Elicitation 훅이 맡는다"
        );
        assert!(notify("idle_prompt", 1100).is_none(), "5분 쿨다운 안");
        assert!(notify("agent_needs_input", 1400).is_some());

        let missing = HookEvent {
            subtype: None,
            ..event_in(HookEventName::Notification, "s", "/w/p")
        };
        assert!(
            engine
                .handle_at(&missing, HostSource::Claude, 9000)
                .notice
                .is_none(),
            "유형을 모르면 침묵"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn background_completion_notice_has_its_own_text_and_cooldown() {
        let dir = state_dir("agent-completed");
        let state = SessionStateStore::new(dir.join("state.json"));
        let engine = engine_with(&state, korean_config());
        let notify = |subtype: &str, at: u64| {
            engine
                .handle_at(
                    &with_subtype(HookEventName::Notification, subtype),
                    HostSource::Claude,
                    at,
                )
                .notice
        };

        assert!(notify("idle_prompt", 1000).is_some());
        let completed = notify("agent_completed", 1010)
            .expect("입력 대기 쿨다운이 백그라운드 완료를 가리면 안 된다");
        assert_eq!(
            completed.envelope.text,
            "백그라운드 작업이 끝났거나 멈췄습니다."
        );
        assert!(
            notify("agent_completed", 1100).is_none(),
            "완료 알림끼리는 5분 쿨다운"
        );
        assert!(notify("agent_completed", 1400).is_some());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn elicitation_and_permission_denied_notices_with_cooldown_for_the_latter() {
        let dir = state_dir("elicit");
        let state = SessionStateStore::new(dir.join("state.json"));
        let engine = engine_with(&state, korean_config());
        let at = |name: HookEventName, t: u64| {
            engine
                .handle_at(&event_in(name, "s", "/w/p"), HostSource::Claude, t)
                .notice
        };

        assert_eq!(
            at(HookEventName::Elicitation, 10).unwrap().envelope.text,
            "추가 입력이 필요합니다."
        );
        assert!(at(HookEventName::PermissionDenied, 20).is_some());
        assert!(
            at(HookEventName::PermissionDenied, 100).is_none(),
            "120초 쿨다운 안"
        );
        assert!(at(HookEventName::PermissionDenied, 141).is_some());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn team_events_are_silent_unless_enabled_and_rate_limited() {
        let dir = state_dir("team");
        let state = SessionStateStore::new(dir.join("state.json"));
        let off = engine_with(&state, korean_config());
        assert!(off
            .handle_at(
                &event_in(HookEventName::TeammateIdle, "s", "/w/p"),
                HostSource::Claude,
                10
            )
            .notice
            .is_none());

        let on = engine_with(
            &state,
            VoxConfiguration {
                team_notices: true,
                ..korean_config()
            },
        );
        let at = |name: HookEventName, t: u64| {
            on.handle_at(&event_in(name, "s", "/w/p"), HostSource::Claude, t)
                .notice
        };
        assert_eq!(
            at(HookEventName::TeammateIdle, 20).unwrap().envelope.text,
            "팀원이 대기 중입니다."
        );
        assert!(at(HookEventName::TeammateIdle, 30).is_none(), "쿨다운");
        assert_eq!(
            at(HookEventName::TaskCompleted, 30).unwrap().envelope.text,
            "작업 항목이 하나 끝났습니다."
        );
        assert!(at(HookEventName::TaskCompleted, 40).is_none(), "쿨다운");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn cooldown_events_stay_quiet_without_a_state_store() {
        let engine = HookEngine::new(None);
        let result = engine.handle_at(
            &event_in(HookEventName::PermissionDenied, "s", "/w/p"),
            HostSource::Claude,
            5,
        );
        assert!(result.notice.is_none());
    }

    #[test]
    fn session_end_forgets_the_session_without_a_notice() {
        let dir = state_dir("end");
        let state = SessionStateStore::new(dir.join("state.json"));
        let engine = engine_with(&state, korean_config());
        engine.handle_at(
            &event_in(HookEventName::SessionStart, "a", "/w/vox"),
            HostSource::Claude,
            10,
        );
        engine.handle_at(
            &event_in(HookEventName::SessionStart, "b", "/w/richell"),
            HostSource::Claude,
            10,
        );
        let both = engine.handle_at(
            &event_in(HookEventName::PermissionRequest, "a", "/w/vox"),
            HostSource::Claude,
            20,
        );
        assert!(both.notice.unwrap().envelope.text.starts_with("vox. "));

        let end = engine.handle_at(
            &event_in(HookEventName::SessionEnd, "b", "/w/richell"),
            HostSource::Claude,
            30,
        );
        assert_eq!(end.stdout, b"{}");
        assert!(end.notice.is_none());
        let alone = engine.handle_at(
            &event_in(HookEventName::PermissionRequest, "a", "/w/vox"),
            HostSource::Claude,
            40,
        );
        assert_eq!(
            alone.notice.unwrap().envelope.text,
            "권한 승인을 기다리고 있습니다.",
            "끝난 세션 때문에 접두가 남지 않는다"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn english_mode_appends_guidance() {
        let english = VoxConfiguration {
            english: true,
            ..Default::default()
        };
        let text = HookEngine::mode_guidance(&english, None);
        assert!(
            text.starts_with("Needs a user decision? pass intent=decision.")
                && text.contains("English listening mode"),
            "{text}"
        );
        let muted = VoxConfiguration {
            english: true,
            muted: true,
            ..Default::default()
        };
        assert_eq!(
            HookEngine::mode_guidance(&muted, None),
            "vox muted: do not call speak."
        );
    }

    #[test]
    fn english_mode_speaks_notices_in_english() {
        let dir = state_dir("english-notices");
        let state = SessionStateStore::new(dir.join("state.json"));
        let english = VoxConfiguration {
            english: true,
            ..Default::default()
        };
        let engine = engine_with(&state, english);
        let say = |event: HookEvent, at: u64| {
            engine
                .handle_at(&event, HostSource::Claude, at)
                .notice
                .unwrap()
                .envelope
                .text
        };
        assert_eq!(
            say(event_in(HookEventName::PermissionRequest, "a", "/w/p"), 0),
            "Waiting for your permission."
        );
        assert_eq!(
            say(with_subtype(HookEventName::StopFailure, "rate_limit"), 0),
            "Stopped: usage limit or server overload."
        );
        assert_eq!(
            say(with_subtype(HookEventName::StopFailure, "billing_error"), 0),
            "Stopped: account problem."
        );
        assert_eq!(
            say(with_subtype(HookEventName::StopFailure, "x"), 0),
            "Stopped: API error."
        );
        assert_eq!(
            say(with_subtype(HookEventName::Notification, "idle_prompt"), 0),
            "Waiting for your input."
        );
        assert_eq!(
            say(
                with_subtype(HookEventName::Notification, "agent_completed"),
                0
            ),
            "Background task finished or stopped."
        );
        assert_eq!(
            say(event_in(HookEventName::Elicitation, "a", "/w/p"), 0),
            "More input is needed."
        );
        assert_eq!(
            say(event_in(HookEventName::PermissionDenied, "a", "/w/p"), 0),
            "Auto mode denied a tool call."
        );
        engine.handle_at(
            &event_in(HookEventName::UserPromptSubmit, "s", "/w/p"),
            HostSource::Claude,
            0,
        );
        assert_eq!(
            say(with_subtype(HookEventName::PreCompact, "auto"), 0),
            "Compacting the context."
        );
        let mut long = event_in(HookEventName::UserPromptSubmit, "l", "/w/p");
        engine.handle_at(&long, HostSource::Claude, 0);
        long.name = HookEventName::Stop;
        assert_eq!(
            say(long.clone(), 60),
            "That task took 1 minute and is done."
        );
        engine.handle_at(
            &HookEvent {
                name: HookEventName::UserPromptSubmit,
                ..long.clone()
            },
            HostSource::Claude,
            100,
        );
        assert_eq!(say(long, 340), "That task took 4 minutes and is done.");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn english_mode_teammate_notices() {
        let dir = state_dir("english-team");
        let state = SessionStateStore::new(dir.join("state.json"));
        let english = VoxConfiguration {
            english: true,
            team_notices: true,
            ..Default::default()
        };
        let engine = engine_with(&state, english);
        let say = |name| {
            engine
                .handle_at(&event_in(name, "a", "/w/p"), HostSource::Claude, 0)
                .notice
                .unwrap()
                .envelope
                .text
        };
        assert_eq!(say(HookEventName::TeammateIdle), "A teammate is idle.");
        assert_eq!(say(HookEventName::TaskCompleted), "A task item is done.");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn mode_guidance_matches_effective_state() {
        use crate::configuration::{ModeRestriction, VoxMode};
        let config = |mode, muted| VoxConfiguration {
            mode,
            muted,
            ..korean_config()
        };
        assert_eq!(
            HookEngine::mode_guidance(&config(VoxMode::Normal, false), None),
            "Needs a user decision? pass intent=decision."
        );
        assert_eq!(
            HookEngine::mode_guidance(&config(VoxMode::Verbose, false), None),
            "Needs a user decision? pass intent=decision."
        );
        assert!(
            HookEngine::mode_guidance(&config(VoxMode::Focus, false), None)
                .ends_with("Mode focus: one sentence.")
        );
        assert!(HookEngine::mode_guidance(
            &config(VoxMode::Quiet, false),
            Some(ModeRestriction::DoNotDisturb)
        )
        .contains("Mode quiet (dnd)"));
        assert!(HookEngine::mode_guidance(
            &config(VoxMode::Quiet, false),
            Some(ModeRestriction::Microphone)
        )
        .contains("Mode quiet (mic)"));
        assert!(
            HookEngine::mode_guidance(&config(VoxMode::Night, false), None)
                .contains("speak only with intent=decision")
        );
        assert_eq!(
            HookEngine::mode_guidance(&config(VoxMode::Night, true), None),
            "vox muted: do not call speak."
        );
    }

    #[test]
    fn prompt_context_carries_guidance_but_subagent_context_does_not() {
        use crate::configuration::VoxMode;
        let configuration = VoxConfiguration {
            mode: VoxMode::Quiet,
            ..Default::default()
        };
        let directory = std::env::temp_dir().join(format!("he-guidance-{}", std::process::id()));
        let state = SessionStateStore::new(directory.join("state.json"));
        let engine = HookEngine::new(None)
            .with_state(&state, configuration)
            .with_dnd_raised(true);
        let prompt = engine.handle_at(
            &event(HookEventName::UserPromptSubmit, "s", None, None, None),
            HostSource::Claude,
            10,
        );
        let text = String::from_utf8(prompt.stdout).unwrap();
        assert!(text.contains("Mode quiet (dnd)"), "{text}");
        assert!(text.contains("intent=decision"), "{text}");
        let context: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert!(
            context["hookSpecificOutput"]["additionalContext"]
                .as_str()
                .unwrap()
                .chars()
                .count()
                < 520
        );
        let sub = engine.handle_at(
            &event(
                HookEventName::SubagentStart,
                "s",
                None,
                Some("explore"),
                None,
            ),
            HostSource::Claude,
            10,
        );
        assert!(!String::from_utf8(sub.stdout)
            .unwrap()
            .contains("intent=decision"));
        std::fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn compaction_without_a_user_prompt_or_within_cooldown_is_silent() {
        let dir = state_dir("compact-subagent");
        let state = SessionStateStore::new(dir.join("state.json"));
        let engine = engine_with(&state, VoxConfiguration::default());
        let compact = |name, session: &str, at| {
            engine
                .handle_at(
                    &HookEvent {
                        subtype: Some("auto".into()),
                        ..event_in(name, session, "/w/p")
                    },
                    HostSource::Codex,
                    at,
                )
                .notice
        };
        // Codex 서브에이전트는 부모 기록을 압축한 채로 시작한다. 사용자 프롬프트가 없던 세션이다.
        assert!(compact(HookEventName::PreCompact, "child", 10).is_none());
        assert!(compact(HookEventName::PostCompact, "child", 11).is_none());
        engine.handle_at(
            &event_in(HookEventName::UserPromptSubmit, "main", "/w/p"),
            HostSource::Codex,
            0,
        );
        assert!(compact(HookEventName::PreCompact, "main", 10).is_some());
        assert!(compact(HookEventName::PostCompact, "main", 12).is_some());
        assert!(
            compact(HookEventName::PreCompact, "main", 20).is_none(),
            "2분 안에 거듭된 압축"
        );
        assert!(compact(HookEventName::PostCompact, "main", 22).is_none());
        assert!(compact(HookEventName::PreCompact, "main", 200).is_some());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn auto_compaction_speaks_before_and_chimes_after_manual_is_silent() {
        let dir = state_dir("compact-auto");
        let state = SessionStateStore::new(dir.join("state.json"));
        let engine = engine_with(&state, korean_config());
        engine.handle_at(
            &event_in(HookEventName::UserPromptSubmit, "s", "/w/p"),
            HostSource::Claude,
            0,
        );
        let before = engine
            .handle_at(
                &with_subtype(HookEventName::PreCompact, "auto"),
                HostSource::Claude,
                10,
            )
            .notice
            .unwrap();
        assert_eq!(before.envelope.text, "컨텍스트를 정리하고 있습니다.");
        assert_eq!(before.cue, None);
        let after = engine
            .handle_at(
                &with_subtype(HookEventName::PostCompact, "auto"),
                HostSource::Claude,
                20,
            )
            .notice
            .unwrap();
        assert!(after.is_cue_only());
        assert_eq!(after.cue, Some(crate::earcon::Earcon::Done));
        assert!(engine
            .handle_at(
                &with_subtype(HookEventName::PreCompact, "manual"),
                HostSource::Claude,
                30
            )
            .notice
            .is_none());
        assert!(engine
            .handle_at(
                &with_subtype(HookEventName::PostCompact, "manual"),
                HostSource::Claude,
                40
            )
            .notice
            .is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn notices_carry_their_earcon() {
        use crate::earcon::Earcon;
        assert_eq!(
            HookEngine::cue_for(HookEventName::PermissionRequest),
            Some(Earcon::Attention)
        );
        assert_eq!(
            HookEngine::cue_for(HookEventName::Notification),
            Some(Earcon::Attention)
        );
        assert_eq!(
            HookEngine::cue_for(HookEventName::Elicitation),
            Some(Earcon::Attention)
        );
        assert_eq!(
            HookEngine::cue_for(HookEventName::PermissionDenied),
            Some(Earcon::Attention)
        );
        assert_eq!(
            HookEngine::cue_for(HookEventName::StopFailure),
            Some(Earcon::Failure)
        );
        assert_eq!(HookEngine::cue_for(HookEventName::Stop), Some(Earcon::Done));
        assert_eq!(
            HookEngine::cue_for(HookEventName::TaskCompleted),
            Some(Earcon::Done)
        );
        assert_eq!(
            HookEngine::cue_for(HookEventName::PostCompact),
            Some(Earcon::Done)
        );
        assert_eq!(HookEngine::cue_for(HookEventName::PreCompact), None);
        assert_eq!(HookEngine::cue_for(HookEventName::TeammateIdle), None);
        let notice = HookEngine::new(None)
            .handle_at(
                &with_subtype(HookEventName::StopFailure, "rate_limit"),
                HostSource::Claude,
                10,
            )
            .notice
            .unwrap();
        assert_eq!(notice.cue, Some(Earcon::Failure));
    }

    #[test]
    fn grok_and_codex_auto_mode_permission_prompt_do_not_emit_permission_notice() {
        let dir = tempfile::tempdir().unwrap();
        let state = SessionStateStore::new(dir.path().join("state.json"));
        let engine = engine_with(&state, VoxConfiguration::default());
        let prompt = HookEvent {
            permission_mode: Some("auto".to_string()),
            ..with_subtype(HookEventName::Notification, "permission_prompt")
        };
        assert!(engine
            .handle_at(&prompt, HostSource::Grok, 100)
            .notice
            .is_none());
        assert!(engine
            .handle_at(&prompt, HostSource::Codex, 100)
            .notice
            .is_none());
        assert!(engine
            .handle_at(&prompt, HostSource::Claude, 100)
            .notice
            .is_some());
    }

    #[test]
    fn gemini_permission_notice_requires_tool_permission_subtype() {
        let engine = HookEngine::new(None);
        let tool_perm = HookEvent {
            subtype: Some("ToolPermission".to_string()),
            ..event_in(HookEventName::PermissionRequest, "g", "/w/p")
        };
        assert!(engine
            .handle_at(&tool_perm, HostSource::Gemini, 10)
            .notice
            .is_some());

        let other = HookEvent {
            subtype: Some("Other".to_string()),
            ..event_in(HookEventName::PermissionRequest, "g", "/w/p")
        };
        assert!(engine
            .handle_at(&other, HostSource::Gemini, 10)
            .notice
            .is_none());

        let missing = event_in(HookEventName::PermissionRequest, "g", "/w/p");
        assert!(engine
            .handle_at(&missing, HostSource::Gemini, 10)
            .notice
            .is_none());
    }

    #[test]
    fn user_prompt_submit_and_muted_sessions_do_not_claim_voice_rotation_slots() {
        let dir = tempfile::tempdir().unwrap();
        let voices = SessionVoiceStore::new(dir.path().join("voices.json"));
        let state = SessionStateStore::new(dir.path().join("state.json"));

        let active = HookEngine::new(Some(&voices)).with_state(&state, VoxConfiguration::default());
        active.handle_at(
            &event(
                HookEventName::UserPromptSubmit,
                "prompt-only",
                None,
                None,
                None,
            ),
            HostSource::Claude,
            1,
        );

        let globally_muted = HookEngine::new(Some(&voices)).with_state(
            &state,
            VoxConfiguration {
                muted: true,
                ..Default::default()
            },
        );
        globally_muted.handle_at(
            &event(
                HookEventName::SessionStart,
                "global-muted",
                None,
                None,
                None,
            ),
            HostSource::Claude,
            2,
        );
        globally_muted.handle_at(
            &event(
                HookEventName::PermissionRequest,
                "global-muted-perm",
                None,
                None,
                None,
            ),
            HostSource::Claude,
            3,
        );

        let session_muted = HookEngine::new(Some(&voices)).with_state(
            &state,
            VoxConfiguration {
                muted_sessions: vec!["sess-muted".to_string()],
                ..Default::default()
            },
        );
        session_muted.handle_at(
            &event(HookEventName::SessionStart, "sess-muted", None, None, None),
            HostSource::Claude,
            4,
        );

        // 위 이벤트들 모두 순환 슬롯을 소비하지 않았으므로 첫 할당은 여전히 announcer이다.
        assert_eq!(voices.claim("first-real").unwrap(), "announcer");
    }

    #[test]
    fn permission_and_failure_notices_carry_expressive_emotions_and_no_tone() {
        let engine = HookEngine::new(None);
        let perm = engine
            .handle_at(
                &event_in(HookEventName::PermissionRequest, "s", "/w/p"),
                HostSource::Claude,
                10,
            )
            .notice
            .unwrap();
        assert_eq!(perm.emotion, SpeechEmotion::Urgent);
        assert_eq!(perm.tone, None);

        let elicit = engine
            .handle_at(
                &event_in(HookEventName::Elicitation, "s", "/w/p"),
                HostSource::Claude,
                11,
            )
            .notice
            .unwrap();
        assert_eq!(elicit.emotion, SpeechEmotion::Urgent);
        assert_eq!(elicit.tone, None);

        let failure = engine
            .handle_at(
                &with_subtype(HookEventName::StopFailure, "rate_limit"),
                HostSource::Claude,
                12,
            )
            .notice
            .unwrap();
        assert_eq!(failure.emotion, SpeechEmotion::Concerned);
        assert_eq!(failure.tone, None);
    }
}
