# Video wallpaper

How Posture plays a video as the wallpaper, why it is built this way, and what it costs.

## How it works

`posture-video` (`crates/video`) is a small program of its own. It opens one file, lets the graphics
card decode it, and hands the decoded pictures to the compositor as they are:

```mermaid
flowchart LR
  F["video file"] --> A["FFmpeg<br/>reads the container"]
  A --> V["VA-API<br/>the card's decoder"]
  V -- "NV12 or P010 dmabuf,<br/>no copy" --> C["compositor"]
  C -- "frame callback:<br/>the next one, please" --> V
```

- **No drawing of its own.** The player has no EGL and no RGB. The compositor scales and crops
  (`wp_viewporter`) and converts the colours, which the player names with `wp_color_representation`.
- **The right colours everywhere.** sway's usual renderer cannot be told how a video's colours are coded,
  and would show HD video with the wrong reds and greens. There the card's video unit makes RGB of each
  picture first. The picture stays on the card; it costs about 10 ms/s and 10 MB more at 1080p, 30/s, and
  no time of the 3D engine.
- **One decoder for all screens.** Each screen has a surface and shows the same pictures.
- **No wake-up without a picture.** The next picture goes out when the compositor asked for one and it
  is due. One that nobody can see is not asked for, so the player then sleeps. After ten seconds the
  decoder goes too, and the video later goes on where it was.
- **It follows the video's own rate.** A video of 30 pictures a second gives the compositor 30 updates a
  second, on a screen of 60 or 120 Hz as well.
- **It never hurries.** There is no sound to keep up with. A decoder that is too slow makes the video
  slower, and pictures are left out only on a screen that is slower than the video.
- **Without help from the card** FFmpeg decodes on the processor. A compositor that does not take the
  dmabuf gets a copy in shared memory.

The shell starts it as the user unit `posture-wallpaper-video.service`
(`crates/system/src/video_wallpaper.rs`) and speaks to it over a socket, one word at a time: `play`,
`pause`, `hide`, `speed 0.5`, `status`. Restarting the shell does not touch it.

**What a bad video file can do.** A decoder may have a fault that a file can use. The player gives up
access to all files but this one, the libraries and the card (Landlock, `crates/video/src/sandbox.rs`).
Its unit takes away the network and limits the memory.

**The still.** For the compositor, the lock screen and the colours a wallpaper is a picture. A video that
is chosen by itself gets its first picture as a still (`crates/system/src/video_still.rs`), made by
`posture-video --first-picture`: only the player opens video files.

**Behind the lock screen** the video plays on where the compositor shows it there, and rests when the
screen goes off. Poise shows its background layer behind the lock and nothing above it, so in Poise the
player sits on that layer. In sway it sits on the bottom layer: there the still is a program's, which may
start again and would cover it. SwayFX can have a command `lock_wallpaper <namespace>`; the locker says
`lock_wallpaper posture-video` before each lock. Other compositors show the still, and the player rests.

## Why FFmpeg

| | Processor time for a picture, 1080p30 | Comes with Posture anyway | Codecs |
|---|---|---|---|
| FFmpeg with VA-API | about 0.6 ms | yes: PipeWire and the screen recorder use it | all, and a decoder on the processor for each |
| GStreamer `va` | about the same without its start-up | partly: the MP4 reader is one more package | all that its plugins cover |
| libva alone | the driver's share is nearly all of it, so there is little to save | yes | each one is code to write and keep |

All three use the same driver. FFmpeg does it in one thread, and has the way back to the processor.

## What it costs

One laptop with Intel Lunar Lake graphics, 2026-12-29, videos made with FFmpeg's test sources. The
compositor is Poise without a screen, drawing on the card at 60 Hz. The computer was busy with other
work, which makes the processor times rough. Wake-ups, the share of time each part of the card is busy,
and memory hardly change with that.

| Video | Player | Processor, player | Wake-ups/s, player | Decoder busy | 3D busy, player + Poise | Memory, player |
|---|---|---|---|---|---|---|
| none, a picture | | 0 | 0 | 0 | 0 | 0 |
| 1080p, 24/s, H.264 | mpvpaper 1.9 | 52 ms/s | 567 | 5.4 % | 0.8 + 2.7 % | 89 MB |
| | `posture-video` | 33 ms/s | 28 | 5.9 % | 0 + 2.8 % | 34 MB |
| 1080p, 30/s, H.264 | mpvpaper 1.9 | 57 ms/s | 566 | 7.1 % | 1.0 + 3.5 % | 76 MB |
| | `posture-video` | 19 ms/s | 37 | 7.4 % | 0 + 3.5 % | 36 MB |
| 1080p, 60/s, H.264 | mpvpaper 1.9 | 153 ms/s | 678 | | | 84 MB |
| | `posture-video` | 40 ms/s | 88 | | | 38 MB |

In sway with two screens at 1080p, 30/s: mpvpaper 80 ms/s and 467 wake-ups, sway 3D 3.1 %.
`posture-video` 25 ms/s and 33 wake-ups, and sway drew nothing: it handed the pictures on as they were.

Poise draws only the part of the video that shows between the windows, and asks a video that is covered
for no more pictures (1080p, 30/s):

| On the desktop | 3D busy, before | 3D busy, now | Player |
|---|---|---|---|
| nothing | 3.5 % | 3.4 % | plays |
| an opaque window over half | 5.1 % | 2.8 % | plays |
| one over all, with gaps or round corners | 5.7 % | 1.8 % | plays |
| one over all of it | 5.8 % | 0 % | sleeps, decoder closed after 10 s |

**Not measured:** the power it takes, other cards than Intel's, and 4K and 60 pictures a second on a
calm computer. On the busy one, 57 of the 60 pictures a second were shown at 1080p.

`dev/video-wallpaper.sh` checks the behaviour from end to end, and with `PSTR_GPU=1` that the player
keeps to its targets: at most 1.5 wake-ups a picture, no picture lost at 30/s, 80 MB, and no wake-up at
all while it is held.
