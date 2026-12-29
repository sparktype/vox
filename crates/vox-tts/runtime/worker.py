#!/usr/bin/env python3
# 로컬 TTS 추론 워커: VoxCPM2 (mlx-audio, 48kHz 네이티브 스트리밍, 줄 단위 JSON 프로토콜 v2).
import base64
import collections
import json
import math
import os
import queue
import struct
import subprocess
import sys
import tempfile
import threading

VOXCPM2_RATE = 48000
PROTOCOL = 2
STREAM_PREFIX_PATCHES = 4
STREAM_CHUNK_PATCHES = 4
MIN_ANCHOR_PATCHES = 6
MAX_ANCHOR_PATCHES = 36
MAX_REF_CACHE = 8
MAX_ANCHOR_CACHE = 4

# stdout은 프로토콜 전용으로 복제해 두고, 라이브러리 출력(파이썬·C 모두)은 stderr로 돌린다.
_OUT = os.fdopen(os.dup(1), "w", buffering=1, encoding="utf-8")
os.dup2(2, 1)
sys.stdout = sys.stderr
_out_lock = threading.Lock()


def emit(obj):
    with _out_lock:
        _OUT.write(json.dumps(obj, ensure_ascii=False) + "\n")
        _OUT.flush()


def encode(samples):
    """f32 little-endian 바이트(bytes) 또는 float 시퀀스를 base64로."""
    if not isinstance(samples, bytes):
        samples = struct.pack(f"<{len(samples)}f", *samples)
    return base64.b64encode(samples).decode("ascii")


def fake_chunks(req, is_cancelled):
    """결정적 사인파. 48kHz, 청크당 0.5초, 총 길이는 글자 수 * 0.1초(최소 한 청크)."""
    # numpy 없이 표준 라이브러리만 쓴다(테스트가 시스템 파이썬으로도 돌 수 있게).
    rate = VOXCPM2_RATE
    total = max(rate // 2, int(len(req.get("text", "")) * 0.1 * rate))
    step = rate // 2
    for start in range(0, total, step):
        if is_cancelled():
            break
        yield [
            0.2 * math.sin(2 * math.pi * 440.0 * i / rate)
            for i in range(start, min(start + step, total))
        ], rate


def _clear_mlx_cache(mx):
    if hasattr(mx, "clear_cache"):
        mx.clear_cache()


def encode_reference(encode_wav, ref_path):
    """참조 음성을 인코드한다. 바로 못 읽는 포맷(m4a)은 macOS 내장 afconvert로 WAV로 바꾼다.

    LaunchAgent의 PATH에는 Homebrew가 없어 ffmpeg에 기댈 수 없다.
    """
    try:
        return encode_wav(ref_path)
    except Exception as e:  # noqa: BLE001
        print(f"참조 음성을 바로 읽지 못해 변환합니다: {e!r}", file=sys.stderr)
    with tempfile.TemporaryDirectory() as directory:
        wav = os.path.join(directory, "reference.wav")
        subprocess.run(
            ["/usr/bin/afconvert", "-f", "WAVE", "-d", "LEI16", ref_path, wav],
            check=True,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            timeout=20,
        )
        return encode_wav(wav)


def make_voxcpm2(model_dir):
    import mlx.core as mx
    import mlx.nn as nn
    import numpy as np
    from mlx_audio.tts.utils import load_model

    model = load_model(model_dir)
    if hasattr(model, "compile_model"):
        try:
            model.compile_model()
        except Exception as e:  # noqa: BLE001
            print(f"compile_model을 건너뜁니다: {e!r}", file=sys.stderr)

    sample_rate = int(getattr(model, "sample_rate", VOXCPM2_RATE))
    ref_cache = collections.OrderedDict()
    anchor_cache = collections.OrderedDict()

    def load_ref_feat(ref_path):
        if not ref_path or not os.path.isfile(ref_path):
            return None
        st = os.stat(ref_path)
        key = (ref_path, st.st_mtime_ns, st.st_size)
        if key in ref_cache:
            ref_cache.move_to_end(key)
            return ref_cache[key]
        try:
            feat = encode_reference(
                lambda path: model._encode_wav(path, padding_mode="right"), ref_path
            )
            mx.eval(feat)
        except Exception as e:  # noqa: BLE001
            # 읽을 수 없는 참조 음성 때문에 모든 발화가 침묵하면 안 된다.
            print(f"참조 음성을 쓸 수 없어 기본 목소리로 말합니다: {e!r}", file=sys.stderr)
            feat = None
        ref_cache[key] = feat
        while len(ref_cache) > MAX_REF_CACHE:
            ref_cache.popitem(last=False)
        return feat

    def store_anchor(anchor_id, patches):
        if not anchor_id or len(patches) < MIN_ANCHOR_PATCHES:
            return
        trimmed = patches[:MAX_ANCHOR_PATCHES]
        feat = mx.concatenate(trimmed, axis=1).squeeze(0)
        mx.eval(feat)
        anchor_cache[anchor_id] = feat
        anchor_cache.move_to_end(anchor_id)
        while len(anchor_cache) > MAX_ANCHOR_CACHE:
            anchor_cache.popitem(last=False)

    def chunks(req, is_cancelled):
        text = req["text"]
        instruct = (req.get("instruct") or "").strip()
        if instruct:
            # 괄호가 중첩되면 VoxCPM2 제어 프롬프트 구분이 깨지므로 제거한다.
            instruct = instruct.replace("(", " ").replace(")", " ").strip()
        ref_audio = req.get("ref_audio")
        anchor_id = req.get("anchor_id")
        cfg_value = float(req.get("cfg_value") or 2.0)
        cfg_value = max(1.0, min(3.5, cfg_value))
        inference_timesteps = int(req.get("inference_timesteps") or 10)
        inference_timesteps = max(4, min(20, inference_timesteps))

        explicit_ref = load_ref_feat(ref_audio) if ref_audio else None
        if ref_audio and explicit_ref is None:
            # 참조 음성을 못 쓰면 첫 문장의 음색을 고정해 문장마다 목소리가 바뀌지 않게 한다.
            anchor_id = f"ref:{ref_audio}"
        if explicit_ref is not None:
            ref_feat = explicit_ref
            capture_anchor = False
        elif anchor_id and anchor_id in anchor_cache:
            anchor_cache.move_to_end(anchor_id)
            ref_feat = anchor_cache[anchor_id]
            capture_anchor = False
        else:
            ref_feat = None
            capture_anchor = bool(anchor_id)

        # 제어 지시는 텍스트 앞 (지시문) 형식으로 붙인다.
        prompt_text = f"({instruct}){text}" if instruct else text
        text_ids = model._tokenize(prompt_text)
        text_token = mx.array(text_ids + [model.audio_start_token], dtype=mx.int32)
        text_length = text_token.shape[0]

        scale_emb = (
            model.args.lm_config.scale_emb if model.args.lm_config.use_mup else 1.0
        )
        latent_dim = model.audio_vae.latent_dim
        patch_size = model.patch_size
        decode_patch_len = patch_size * model.audio_vae.decode_chunk_size
        max_tokens = min(max(len(text) * 6, 120), 400)
        min_tokens = 2
        warmup_patches = 1 if (instruct and ref_feat is None) else 0

        try:
            if ref_feat is not None:
                ref_tokens, ref_feats, ref_t_mask, ref_a_mask = model._make_ref_prefix(
                    ref_feat
                )
                text_pad_feat = mx.zeros((text_length, patch_size, latent_dim))
                text_token = mx.concatenate([ref_tokens, text_token])
                audio_feat = mx.concatenate([ref_feats, text_pad_feat], axis=0)
                text_mask = mx.concatenate(
                    [ref_t_mask, mx.ones(text_length, dtype=mx.float32)]
                )
                audio_mask = mx.concatenate(
                    [ref_a_mask, mx.zeros(text_length, dtype=mx.float32)]
                )
            else:
                audio_feat = mx.zeros((text_length, patch_size, latent_dim))
                text_mask = mx.ones(text_length, dtype=mx.float32)
                audio_mask = mx.zeros(text_length, dtype=mx.float32)

            text_token = text_token[None, :]
            audio_feat = audio_feat[None, :, :, :]

            text_embed = model.base_lm.embed_tokens(text_token) * scale_emb
            dtype = text_embed.dtype
            text_mask = text_mask[None, :].astype(dtype)
            audio_mask = audio_mask[None, :].astype(dtype)

            feat_embed = model.enc_to_lm_proj(
                model.feat_encoder(audio_feat.astype(dtype))
            )
            combined_embed = (
                text_mask[:, :, None] * text_embed
                + audio_mask[:, :, None] * feat_embed
            )
            prefix_feat_cond = audio_feat[:, -1, :, :]

            enc_outputs, lm_cache = model.base_lm(combined_embed)
            enc_outputs = (
                model.fsq_layer(enc_outputs) * audio_mask[:, :, None]
                + enc_outputs * text_mask[:, :, None]
            )
            lm_hidden = enc_outputs[:, -1, :]

            residual_input = model.fusion_concat_proj(
                mx.concatenate(
                    [enc_outputs, audio_mask[:, :, None] * feat_embed], axis=-1
                )
            )
            residual_outputs, res_cache = model.residual_lm(residual_input)
            residual_hidden = residual_outputs[:, -1, :]

            generated_patches = []
            emitted_patches = 0

            def decode_window(up_to):
                nonlocal emitted_patches
                if up_to <= emitted_patches:
                    return None
                ctx_start = max(0, emitted_patches - STREAM_PREFIX_PATCHES)
                ctx_count = emitted_patches - ctx_start
                window = mx.concatenate(generated_patches[ctx_start:up_to], axis=1)
                window_flat = window.reshape(1, -1, model.feat_dim)
                wav = model.audio_vae.decode(window_flat).flatten()
                if ctx_count > 0:
                    trim = ctx_count * decode_patch_len
                    wav = wav[trim:]
                mx.eval(wav)
                emitted_patches = up_to
                pcm = np.asarray(wav.astype(mx.float32), dtype="<f4")
                if pcm.size == 0:
                    return None
                return pcm.tobytes()

            for step in range(max_tokens + warmup_patches):
                if is_cancelled():
                    return

                dit_h1 = model.lm_to_dit_proj(lm_hidden)
                dit_h2 = model.res_to_dit_proj(residual_hidden)
                dit_h = mx.concatenate([dit_h1, dit_h2], axis=-1)
                cond_in = prefix_feat_cond.transpose(0, 2, 1)

                pred_feat = model.feat_decoder.sample(
                    mu=dit_h,
                    n_timesteps=inference_timesteps,
                    patch_size=patch_size,
                    cond=cond_in,
                    cfg_value=cfg_value,
                )
                pred_feat = pred_feat.transpose(0, 2, 1)

                if step >= warmup_patches:
                    generated_patches.append(pred_feat[:, None, :, :])
                    if len(generated_patches) - emitted_patches >= STREAM_CHUNK_PATCHES:
                        pcm = decode_window(len(generated_patches))
                        if pcm is not None:
                            yield pcm, sample_rate

                curr_embed = model.enc_to_lm_proj(
                    model.feat_encoder(pred_feat[:, None, :, :].astype(dtype))
                )
                stop_logits = model.stop_head(nn.silu(model.stop_proj(lm_hidden)))
                stop_flag = mx.argmax(stop_logits, axis=-1).item()
                if step - warmup_patches > min_tokens and stop_flag == 1:
                    break

                new_lm_out, lm_cache = model.base_lm(
                    inputs_embeds=curr_embed, cache=lm_cache
                )
                lm_hidden = model.fsq_layer(new_lm_out[:, -1, :])

                curr_residual_input = model.fusion_concat_proj(
                    mx.concatenate([lm_hidden[:, None, :], curr_embed], axis=-1)
                )
                new_res_out, res_cache = model.residual_lm(
                    inputs_embeds=curr_residual_input, cache=res_cache
                )
                residual_hidden = new_res_out[:, -1, :]
                prefix_feat_cond = pred_feat

            if not is_cancelled() and len(generated_patches) > emitted_patches:
                pcm = decode_window(len(generated_patches))
                if pcm is not None:
                    yield pcm, sample_rate

            if capture_anchor and not is_cancelled():
                store_anchor(anchor_id, generated_patches)
        finally:
            _clear_mlx_cache(mx)

    return chunks, sample_rate


def serve(model_dir):
    requests = queue.Queue()
    cancelled = collections.OrderedDict()  # 취소된 요청 id(순서 있는 집합).
    lock = threading.Lock()
    finished = collections.deque(maxlen=256)  # 방금 끝난 id: 뒤늦게 온 cancel을 버린다.

    def handle(raw):
        msg = json.loads(raw.decode("utf-8"))
        if not isinstance(msg, dict):
            raise ValueError("JSON 객체가 아닙니다")
        op, rid = msg.get("op"), msg.get("id")
        if op == "shutdown":
            return True
        if op not in ("synthesize", "cancel"):
            raise ValueError(f"알 수 없는 op: {op!r}")
        if isinstance(rid, bool) or not isinstance(rid, (int, str)):
            raise ValueError("id가 정수나 문자열이 아닙니다")
        if op == "synthesize":
            if not isinstance(msg.get("text"), str):
                raise ValueError("text가 문자열이 아닙니다")
            requests.put(msg)
        else:
            with lock:
                if rid not in finished:
                    cancelled[rid] = None
                    while len(cancelled) > 256:
                        cancelled.popitem(last=False)
        return False

    def reader():
        try:
            for raw in sys.stdin.buffer:
                try:
                    if handle(raw):
                        break
                except Exception as e:  # noqa: BLE001  한 줄만 건너뛴다.
                    print(f"입력 한 줄을 건너뜁니다: {e!r}", file=sys.stderr)
        finally:
            os._exit(0)

    threading.Thread(target=reader, daemon=True).start()

    try:
        if os.environ.get("VOX_WORKER_FAKE") == "1":
            import time

            time.sleep(float(os.environ.get("VOX_WORKER_FAKE_LOAD_SECONDS", "0")))
            chunks, rate, model = fake_chunks, VOXCPM2_RATE, "fake"
        else:
            chunks, rate = make_voxcpm2(model_dir)
            model = os.path.basename(os.path.normpath(model_dir))
    except Exception as e:  # noqa: BLE001
        print(f"모델을 불러오지 못했습니다: {e!r}", file=sys.stderr)
        emit(
            {
                "event": "error",
                "id": None,
                "code": "model_load_failed",
                "message": "모델을 불러오지 못했습니다.",
            }
        )
        return 1

    emit({"event": "ready", "protocol": PROTOCOL, "sample_rate": rate, "model": model})

    while True:
        req = requests.get()
        rid = req.get("id")
        was_cancelled = False

        def is_cancelled():
            with lock:
                return rid in cancelled

        try:
            was_cancelled = is_cancelled()
            generated = () if was_cancelled else chunks(req, is_cancelled)
            for seq, (pcm, pcm_rate) in enumerate(generated):
                if is_cancelled():
                    was_cancelled = True
                    break
                emit(
                    {
                        "event": "chunk",
                        "id": rid,
                        "seq": seq,
                        "pcm": encode(pcm),
                        "sample_rate": pcm_rate,
                    }
                )
                if chunks is fake_chunks:
                    import time

                    time.sleep(0.02)
            with lock:
                was_cancelled = was_cancelled or rid in cancelled
                cancelled.pop(rid, None)
                finished.append(rid)
            emit({"event": "done", "id": rid, "cancelled": was_cancelled})
        except Exception as e:  # noqa: BLE001
            print(f"합성 실패: {e!r}", file=sys.stderr)
            with lock:
                cancelled.pop(rid, None)
                finished.append(rid)
            emit(
                {
                    "event": "error",
                    "id": rid,
                    "code": "synthesis_failed",
                    "message": "음성을 합성하지 못했습니다.",
                }
            )


def download(repo, dest, revision, force=False):
    try:
        from huggingface_hub import snapshot_download

        snapshot_download(
            repo, local_dir=dest, revision=revision, force_download=force
        )
    except Exception as e:  # noqa: BLE001
        print(
            f"모델을 내려받지 못했습니다. 네트워크를 확인한 뒤 다시 시도해 주세요. ({e!r})",
            file=sys.stderr,
        )
        return 1
    return 0


def main(argv):
    if len(argv) == 3 and argv[1] == "serve":
        return serve(argv[2])
    if len(argv) in (6, 7) and argv[1] == "download" and argv[4] == "--revision":
        if len(argv) == 7 and argv[6] != "--force":
            print(
                "사용법: worker.py download <repo> <dir> --revision <sha> [--force]",
                file=sys.stderr,
            )
            return 2
        return download(argv[2], argv[3], argv[5], force=len(argv) == 7)
    if len(argv) >= 2 and argv[1] == "download":
        print(
            "사용법: worker.py download <repo> <dir> --revision <sha> [--force] (--revision은 필수입니다)",
            file=sys.stderr,
        )
        return 2
    print(
        "사용법: worker.py serve <model_dir> | download <repo> <dir> --revision <sha> [--force]",
        file=sys.stderr,
    )
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
