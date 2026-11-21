# Sound: SoundExt channels and the mixer

This covers how the game plays sounds; the ADP1 data format is in
[audio-format.md](audio-format.md). It is taken from `W4/SoundExt.dll`
(message handler at 0x100014A0, play at 0x10001980, streaming at
0x10001A70) and play44's animation code. Our version is in
`crates/wa-engine/src/sound.rs`.

## SoundExt

SoundExt opens the Miles Sound System driver at 22,050 Hz, 16-bit stereo,
and allocates **six channels** (MSS sample handles).

- **`CH0`…`CH5` in `[Common]`** set each channel's format: 1 = mono,
  anything else = stereo. BOOK.INI sets all six to 1.
- **Double buffering:** each channel streams through two buffers (32 KB
  mono, 64 KB stereo) that are refilled by decoding ADPCM.

A channel plays one sound at a time. SoundExt sends no events: no script
learns when a sound ends.

| message | args | behaviour |
|---|---|---|
| 0x9D0A | (wave, channel) | Look up `WAVE` wave. If it exists, end the channel's current sound and start this one at 22,050 Hz, so a pause no longer applies (it stopped the old sample). A missing wave leaves the channel alone. |
| 0x9D0B | (wave, channel) | wave ≠ 0: stop every channel playing it. wave = 0: stop `channel`, or all channels if channel = 0. |
| 0x88EE SetSoundVolume | (channel, mB) | Channel volume level = round(127 / 2^(−mB/1000)), at most 127. Channels ≥ 6 are ignored. |
| 0x9D0C | (channel, flag) | flag ≠ 0 pauses the channel; 0 resumes it if it has a sound. |
| 0x9D09 | | Refill every channel's buffers. Play44 sends it every pass of its loop. |
| 0x9D0D | (what) | what = 2 returns the driver handle; otherwise 0. |

**Volume.** The scripts' `wSetVolume(channel, volume)` (0–100, in
`onwSetVolume`) calls `SetSoundVolume(channel, −(100 − volume) × 50)`.

- The level halves every 20 volume points: 100 → 127, 80 → 64, 0 → 4.
- MSS levels scale amplitude linearly, so we use gain = level / 127.

**Does a new sound reset the volume?** Play calls `AIL_init_sample` on
the channel, which in MSS may reset the volume to its default. The
scripts, though, clearly expect the volume to persist and to apply to the
next sound:
- `wSetVolume(0, _VolumeVoice)` before speech, then back to `_VolumeSFX`;
- the ambience channel is ducked during dialogue;
- music fades on channel 3.

We keep each channel's volume across sounds. With the default volumes
(100) both readings sound the same.

## Who plays what

Everything goes through animations: an `ANIM` sound track (kind 2) plays
its token with 0x9D0A(token, **param = channel**).
- **Stop:** when the animation ends or is killed, play44 sends
  0x9D0B(current token, 0) for each sound track.
- **Suspend:** SuspendAnimation sends 0x9D0C(param, flag).
- **Chunked sounds:** a sound inside an animation bundle is split into
  `WAVE` entries that share one id. Together they form one stream
  (`Libraries::find_chunks`).

Channel use by convention (from the scripts):

| channel | use |
|---|---|
| 0 | Thrall: speech and footsteps (`_VolumeVoice` / `_VolumeSFX`) |
| 1 | other characters' speech, effects |
| 2 | ambience (`_AmbienceChannel`; a looping `Ambient` animation) |
| 3 | music (`wMusicStart` picks a random track from `Table:MusicSets`; `wMusicFade` steps the volume down every 60 ms) |

`wMusicStart`, `wAmbienceStart`, `wSetVolume` and `wMusicFade` are script
events, not engine services. Some pages fire `wAmbienceStart` without a
handler, which is harmless.

## Cutscene audio

Smacker files carry their own soundtrack; in the original, SMACKW32
played it. The cutscenes here hold Bink audio, see
[smacker.md](smacker.md).
- **Feeding:** our player decodes each frame's audio chunk as the frame
  is shown and queues it in the mixer as a stream.
- **Ending:** SmackerStop drops the stream at once. A video that ends by
  itself lets its queued audio play out.
- **Pausing:** SmackerSuspend pauses the stream.
- **Looping:** a looping video restarts its audio decoder.
- **Overflow:** the queue is capped at 10 s, in case nothing is pulling
  audio.

## Our mixer

`Mixer::mix(out, rate)` writes interleaved stereo at any output rate:
- each channel resampled linearly, scaled by its level, and summed;
- the cutscene streams added on top;
- the result clipped to [−1, 1].

Whoever owns the output pulls from it:
- a sound-card callback (the window, item 5);
- `sound::Capture` for headless runs (`Engine::run_for_capturing`,
  `wa-tool boot --wav`). It pulls after every engine step, so sounds
  start within a step of when the scripts start them.

The mixer sits behind `Arc<Mutex<…>>` in `World::sound`, so an audio
thread can share it.
