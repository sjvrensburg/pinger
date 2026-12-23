#!/usr/bin/env bash
# EchoMimicV3 flash-pro (8 steps) on the ROCm GPU: Moss portrait + a Qwen3-TTS line -> talking clip.
# Usage: run.sh TAG IMAGE AUDIO FRAMES [SIZE] [SEED] [PROMPT]
# Output: ../TAG/<image>_output.mp4 and ../TAG.log (with /usr/bin/time -v).
set -u
O=$(cd "$(dirname "$0")/../.." && pwd)/out/moss-video-2026-12-18
M=$HOME/models/echomimic-v3
TAG=$1 IMG=$(realpath "$2") AUD=$(realpath "$3") FRAMES=$4 SIZE=${5:-512} SEED=${6:-43}
PROMPT=${7:-"An older man with a headset is speaking into the microphone, steady, small natural head movements, blinking."}
mkdir -p "$O/$TAG"
cd "$HOME/src/echomimic_v3" || exit 1
/usr/bin/time -v "$HOME/venvs/echomimic/bin/python" infer_flash.py \
  --image_path "$IMG" --audio_path "$AUD" --prompt "$PROMPT" \
  --num_inference_steps 8 --config_path config/config.yaml \
  --model_name "$M/Wan2.1-Fun-V1.1-1.3B-InP" \
  --transformer_path "$M/echomimicv3-flash-pro/diffusion_pytorch_model.safetensors" \
  --wav2vec_model_dir "$M/chinese-wav2vec2-base" --save_path "$O/$TAG" \
  --sampler_name Flow_Unipc --video_length "$FRAMES" --guidance_scale 6.0 --audio_guidance_scale 3.0 \
  --seed "$SEED" --weight_dtype bfloat16 --sample_size "$SIZE" "$SIZE" --fps 25 --negative_prompt "" --shift 5.0 \
  > "$O/$TAG.log" 2>&1
echo "exit $? $TAG"
grep -E "Elapsed|Maximum resident" "$O/$TAG.log"
