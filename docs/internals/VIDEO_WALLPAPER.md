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
  picture first. The picture stays on the card; it costs a few ms/s and 10 MB more at 1080p, 30/s, and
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

**Black on battery.** With the battery saver's wallpaper on "Black" the video is hidden and the
background behind it is black. The background has one owner, `posture_system::wallpaper`: the shell's
start, a picked wallpaper, a reload of the compositor's config and `posture settings` all send it from
there, and while black is wanted it sends black in the picture's place. The file
`$XDG_RUNTIME_DIR/posture/wallpaper-black` holds that decision for every process. It does not say what the
screen shows: the compositor cannot be asked, and the file may outlive a restart, a reload and a login.
So the shell sends the background each time it starts. Only a reload shows the config's own
picture for a moment, because the compositor draws that before it tells anyone.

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

## Why it has no hardware plane of its own

The screen could show the video on its lowest plane, with the desktop on a see-through plane above it.
A new picture would then need no drawing. Poise does not do this. A test program tried it on the
screen of a laptop with Intel Lunar Lake graphics (2880 x 1800, 60 Hz, kernel 7.3, on battery):

- **It works.** The kernel took the decoder's NV12 pictures under a see-through desktop, scaled to the
  screen, at 1080p and in 4K. At 1080p, 30/s, no picture was late.
- **It can be seen.** On a board of squares, drawn and from the plane in turn, the squares showed. The two
  pictures differ, so a change between plane and drawing would show too. The cause was not looked for;
  the screen's scaling filter and colour conversion are the likely ones.
- **The gain is small and not proven.** At 1080p, 30/s, the 3D engine went from 1.7 % (one pass) or 3.7 %
  (two, near what Poise takes) to 0. Other programs were busy during most of the 45 slots of 3 seconds,
  and over all of them the power shows nothing: 1.1 W less for the plane than for one pass, with a
  standard error of 1.8 W. The 15 slots with less than 8 % processor load, picked afterwards, hint at
  0.10 to 0.15 W less for the package without its cores, with a standard error of 0.05 W.

It would help only where no window covers the video, and needs a large change to how Poise drives the
screen. Not measured: 4K and 60/s, where drawing costs the most (the table below), and so the gain may be
larger. Whoever takes this up again should repeat each slot in which other programs were busy.

## What it costs

One laptop with Intel Lunar Lake graphics, 2026-12-29, videos made with FFmpeg's test sources. The
compositor is Poise without a screen, of the video's size, drawing on the card at 60 Hz. The computer was
calm. Each row is one run of five seconds, so processor times are good to a few ms/s. "a + b" is the
player and Poise.

| Video | Player | Processor, ms/s | Wake-ups/s, player | Decoder busy | 3D busy | Memory, player |
|---|---|---|---|---|---|---|
| none, a picture | | 0 | 0 | 0 | 0 | 0 |
| 1080p, 24/s, H.264 | mpvpaper 1.9 | 41 + 17 | 453 | 6.3 % | 1.0 + 3.4 % | 99 MB |
| | `posture-video` | 16 + 11 | 24 | 6.3 % | 0 + 3.3 % | 37 MB |
| 1080p, 30/s, H.264 | mpvpaper 1.9 | 38 + 19 | 528 | 7.8 % | 1.2 + 4.1 % | 98 MB |
| | `posture-video` | 8 + 15 | 30 | 7.8 % | 0 + 4.2 % | 37 MB |
| 1080p, 60/s, H.264 | mpvpaper 1.9 | 70 + 36 | 799 | 15.2 % | 2.5 + 8.2 % | 98 MB |
| | `posture-video` | 16 + 20 | 110 | 15.4 % | 0 + 8.4 % | 37 MB |
| 4K, 24/s, HEVC | mpvpaper 1.9 | 38 + 11 | 452 | 15.2 % | 2.5 + 11.9 % | 164 MB |
| | `posture-video` | 15 + 12 | 25 | 14.9 % | 0 + 11.1 % | 66 MB |
| 4K, 30/s, HEVC | mpvpaper 1.9 | 47 + 11 | 507 | 17.8 % | 3.0 + 14.0 % | 162 MB |
| | `posture-video` | 21 + 16 | 31 | 18.4 % | 0 + 13.3 % | 65 MB |
| 4K, 60/s, HEVC | mpvpaper 1.9 | 158 + 61 | 714 | 38.3 % | 6.1 + 26.6 % | 163 MB |
| | `posture-video` | 34 + 23 | 96 | 34.9 % | 0 + 26.2 % | 65 MB |

Every picture was shown and none late, at 24, 30 and 60 a second, in 1080p and at 30 and 60 in 4K. On a
computer that is very busy some of 60 come late (56 a second were shown at 1080p, 49 in 4K). The memory is
the process's own; the pictures on the card take 30 MB more at 1080p and 94 MB in 4K (mpvpaper: 72 and
about 240 MB).

In sway with two screens of 1080p, where the player also makes RGB of an HD video:

| Video | Player | Processor, ms/s, player + sway | Wake-ups/s, player | 3D busy, player + sway |
|---|---|---|---|---|
| 1080p, 30/s, H.264 | mpvpaper 1.9 | 25 + 7 | 496 | 2.1 + 3.2 % |
| | `posture-video` | 11 + 4 | 30 | 0 + 0 % |
| 4K, 30/s, HEVC | mpvpaper 1.9 | 36 + 8 | 483 | 3.2 + 2.9 % |
| | `posture-video` | 34 + 4 | 31 | 0 + 0 % |

sway drew nothing with `posture-video`: it handed the pictures on as they were.

Poise draws only the part of the video that shows between the windows, and asks a video that is covered
for no more pictures (1080p, 30/s):

| On the desktop | 3D busy, before | 3D busy, now | Player |
|---|---|---|---|
| nothing | 3.5 % | 3.4 % | plays |
| an opaque window over half | 5.1 % | 2.8 % | plays |
| one over all, with gaps or round corners | 5.7 % | 1.8 % | plays |
| one over all of it | 5.8 % | 0 % | sleeps, decoder closed after 10 s |

**Not measured:** the power the player and Poise take, other cards than Intel's, and several days without
a stop.

`dev/video-wallpaper.sh` checks the behaviour from end to end, and with `PSTR_GPU=1` that the player
keeps to its targets: at most 1.5 wake-ups a picture, no picture lost at 30/s, 80 MB, and no wake-up at
all while it is held.
