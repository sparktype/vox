// 설치가 끝난 뒤 스피커와 모델이 살아 있는지 한 문장으로 확인한다.
// 데몬이나 오디오가 없어도 설치 자체는 실패로 만들지 않고 doctor 오류만 남긴다.
use crate::configuration::VoxConfiguration;
use crate::diagnostics::Diagnostics;
use crate::earcon::Earcon;
use crate::paths::VoxPaths;
use crate::speech_emotion::SpeechEmotion;
use crate::speech_envelope::SpeechEnvelope;
use crate::speech_lane::SpeechLane;
use crate::speech_request::{SpeechPriority, SpeechRequest};
use crate::unix_socket::UnixSocketClient;
use std::path::Path;
use std::time::Duration;

pub struct InstallChime;

impl InstallChime {
    pub const TEXT: &'static str = "설치가 끝났습니다. 이제 에이전트가 말하면 들려 드립니다.";

    pub const TEXT_ENGLISH: &'static str = "Install complete. You'll now hear your agent speak.";

    pub fn preview(english: bool, voice: String) -> SpeechRequest {
        let mut request = Self::request(english);
        request.cue = None;
        request.envelope.voice = voice;
        request.agent_type = Some(
            if english {
                "vox.preview.en"
            } else {
                "vox.preview.ko"
            }
            .into(),
        );
        request.envelope.text = if english {
            "Good morning! Let's start with a simple question."
        } else {
            "안녕하세요! 오늘 작업을 함께 살펴보고 다음 단계를 정해 볼게요."
        }
        .into();
        request
    }

    pub fn preview_language(request: &SpeechRequest) -> Option<bool> {
        match (request.lane, request.agent_type.as_deref()) {
            (SpeechLane::Work, Some("vox.preview.en")) => Some(true),
            (SpeechLane::Work, Some("vox.preview.ko")) => Some(false),
            _ => None,
        }
    }

    pub fn request(english: bool) -> SpeechRequest {
        SpeechRequest {
            envelope: SpeechEnvelope {
                v: 1,
                text: if english {
                    Self::TEXT_ENGLISH
                } else {
                    Self::TEXT
                }
                .to_string(),
                voice: if english {
                    "announcer_male"
                } else {
                    "announcer"
                }
                .to_string(),
                speed: 0.93,
                volume: 0.85,
            },
            priority: SpeechPriority::Main,
            lane: SpeechLane::Work,
            emotion: SpeechEmotion::Neutral,
            tone: None,
            agent_type: None,
            decision: false,
            cue: Some(Earcon::Done),
            replayed: false,
            session: None,
        }
    }

    /// 설치 직후의 다음 단계 안내. 런타임이 없으면 데몬은 파킹만 하므로 음성 확인 대신 이것을 보여 준다.
    pub const INIT_NEXT_STEP: &'static str = "다음으로 `vox init`을 실행해 주세요.";

    /// 런타임이 정상이면 설치 완료 음성을 시도하고 `None`을 돌려준다.
    /// 정상이 아니면 음성을 건너뛰고(`chime_unavailable`도 남기지 않음) 다음 단계 안내를 돌려준다.
    pub fn play_or_next_step(home: &Path) -> Option<&'static str> {
        Self::play_or_next_step_within(home, UnixSocketClient::STARTUP_WAIT)
    }

    fn play_or_next_step_within(home: &Path, wait: Duration) -> Option<&'static str> {
        let runtime = crate::runtime_init::RuntimePaths::for_home(home);
        if !crate::runtime_init::RuntimeState::inspect(&runtime).healthy() {
            return Some(Self::INIT_NEXT_STEP);
        }
        Self::try_play_within(home, wait);
        None
    }

    /// 방금 올린 데몬이 소켓을 열 때까지 기다린 뒤 보낸다. 실패해도 호출자는 설치 성공으로 끝낸다.
    pub fn try_play(home: &Path) {
        Self::try_play_within(home, UnixSocketClient::STARTUP_WAIT);
    }

    fn try_play_within(home: &Path, wait: Duration) {
        let socket = VoxPaths::for_home(home).socket_url;
        let client = UnixSocketClient::new(socket);
        let request =
            Self::request(VoxConfiguration::load(&VoxPaths::for_home(home).config_url).english);
        if client.wait_until_reachable(wait) && client.submit(&request).is_ok() {
            return;
        }
        let _ = Diagnostics::new(home).record_error(
            "install",
            "chime_unavailable",
            "설치는 끝났지만 확인 음성을 재생하지 못했습니다. 스피커와 vox doctor를 확인해 주세요.",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn home() -> PathBuf {
        let url = PathBuf::from("/tmp").join(format!(
            "chime-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&url).unwrap();
        url
    }

    #[test]
    fn chime_is_one_polite_sentence_on_the_work_lane() {
        let request = InstallChime::request(false);
        assert_eq!(
            request.envelope.text,
            "설치가 끝났습니다. 이제 에이전트가 말하면 들려 드립니다."
        );
        assert_eq!(request.envelope.voice, "announcer");
        assert_eq!(request.lane, SpeechLane::Work);
        assert_eq!(request.tone, None);
        assert_eq!(request.cue, Some(Earcon::Done));
        assert!(request.envelope.validate().is_ok());
    }

    #[test]
    fn english_mode_uses_the_english_sentence() {
        let request = InstallChime::request(true);
        assert_eq!(
            request.envelope.text,
            "Install complete. You'll now hear your agent speak."
        );
        assert_eq!(request.envelope.voice, "announcer_male");
        assert_eq!(request.tone, None);
        assert!(request.envelope.validate().is_ok());
    }

    #[test]
    fn uninitialized_runtime_skips_the_chime_and_points_to_init() {
        let home = home();
        let next = InstallChime::play_or_next_step_within(&home, Duration::from_millis(200));
        assert_eq!(next, Some("다음으로 `vox init`을 실행해 주세요."));
        assert!(
            Diagnostics::new(&home).current_error().is_none(),
            "chime_unavailable을 남기지 않는다"
        );
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn healthy_runtime_still_tries_the_chime() {
        let home = home();
        crate::runtime_init::write_healthy_runtime_for_test(&home);
        let next = InstallChime::play_or_next_step_within(&home, Duration::from_millis(200));
        assert_eq!(next, None);
        assert_eq!(
            Diagnostics::new(&home).current_error().unwrap().code,
            "chime_unavailable"
        );
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn missing_daemon_records_a_doctor_error_and_does_not_panic() {
        let home = home();
        InstallChime::try_play_within(&home, Duration::from_millis(200));
        let error = Diagnostics::new(&home)
            .current_error()
            .expect("doctor 기록");
        assert_eq!(error.code, "chime_unavailable");
        assert!(error.message.contains("확인해 주세요"));
        fs::remove_dir_all(&home).ok();
    }
}
