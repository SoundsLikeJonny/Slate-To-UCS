---
type: added
---

`slate-audio` decodes four- and eight-channel WAVE with a named `DownmixPolicy`: `Quad` folds
FL, FR, BL and BR at 1.0, 1.0, 0.7071 and 0.7071, `Surround71` folds FL, FR, FC, LFE, BL, BR, SL
and SR at 1.0, 1.0, 1.0, 0.0, 0.7071, 0.7071, 0.5 and 0.5, and `Average` covers every other
count. A policy asked for a count it does not describe returns `ChannelCountMismatch` instead of
averaging flat, and `AudioBuffer::to_transcription_input` now picks the policy from the channel
count.

Polywav files are detected from their several `data` chunks and their iXML take list, decoded by
re-interleaving the chunks into the file's full channel count, and reported as `TakeInfo` entries
with the take name, channel range, sample offset and length. `WavFile` and `SourceInfo` report the
channel layout (`mono`, `stereo`, `quad`, `5.1`, `7.1`, or `unknown`) from the
`WAVE_FORMAT_EXTENSIBLE` channel mask when the file carries one and from the channel count
otherwise. A new fixture, `fixtures/audio/polywav_8ch.wav` (1074 bytes), covers the eight-channel
two-chunk case.
