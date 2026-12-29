//! `posture-video`: plays a video file as the wallpaper.
//!
//! A process of its own, because a video file is not to be trusted and a decoder can fail: the
//! desktop goes on without it. It reads one file, talks to the compositor and the graphics card,
//! and takes a few words on a socket ([`control`]).
//!
//! It costs one wake-up for each picture while somebody can see the video, and none at all while
//! nobody can: the compositor then does not ask for the next picture, and there is no clock here
//! that runs without that. After [`KEEP_DECODER`] out of sight the decoder and its memory go too.

pub mod control;
pub mod decode;
mod ffi;
pub mod pace;
mod sandbox;
mod screens;

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use control::{Control, Word};
use decode::{Decoder, Info, Picture, Who};
use pace::Clock;
use screens::{Desktop, Layer};

/// How long the decoder waits, out of sight or paused, before it goes.
const KEEP_DECODER: Duration = Duration::from_secs(10);

/// Out of sight for less than this is a compositor that was slow: the video does not wait for it.
const BLINK: Duration = Duration::from_millis(250);

/// How many pictures the video may lag behind its clock. A video at the rate of the screen that
/// was a few milliseconds late then shows the next picture as soon as it can. Its clock put right
/// at once would let a whole refresh pass each time.
const LAG: u32 = 3;

/// Messages of the compositor are read when a picture is due, so that they cost no wake-up of
/// their own. Not when that is further away than this.
const SOON: Duration = Duration::from_millis(100);

/// The monotonic clock.
pub(crate) fn now() -> Duration {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: writes the one structure it is given.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

pub struct Options {
    pub file: PathBuf,
    pub socket: Option<PathBuf>,
    pub speed: f64,
    pub wanted: Wanted,
    pub who: Who,
    pub layer: Layer,
}

/// What the user asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    Play,
    Pause,
    /// Nothing on the screens: what is behind shows.
    Hide,
}

struct Player {
    options: Options,
    card: Option<PathBuf>,
    /// The card cannot make RGB of its pictures.
    as_coded: bool,
    decoder: Option<Decoder>,
    /// Kept for [`Player::status`] while there is no decoder.
    info: Option<Info>,
    /// On the screens.
    shown: Option<Rc<Picture>>,
    /// Decoded ahead, so that it is ready when it is due.
    next: Option<Rc<Picture>>,
    clock: Clock,
    /// When `next` goes out.
    moment: Option<Duration>,
    wanted: Wanted,
    speed: f64,
    /// Since when no screen has asked for a picture.
    unseen: Option<Duration>,
    /// Since when it stands still, paused.
    still: Option<Duration>,
    counts: Counts,
}

#[derive(Default)]
struct Counts {
    shown: u64,
    /// Shown after their time, which put off all that follow.
    late: u64,
    wakeups: u64,
}

/// The program: `posture-video [--socket PATH] [--speed N] [--state play|pause|hide]
/// [--layer background|bottom] [--] FILE`,
/// or `posture-video --first-picture FILE`, which writes that picture as a PNG and plays nothing.
pub fn main() -> ! {
    let mut args = std::env::args_os().skip(1).peekable();
    let done = if args.next_if(|a| a == "--first-picture").is_some() {
        let file = args.next().ok_or("no file".to_string());
        file.and_then(|f| first_picture(Path::new(&f)))
    } else {
        options(args).and_then(run)
    };
    if let Err(why) = done {
        log::error!("{why}");
        std::process::exit(1);
    }
    std::process::exit(0)
}

/// The first picture of `file` as a PNG on the standard output, for the lock screen, the colours
/// and wherever else a still is wanted. No unit holds this process, so it holds itself: a file made
/// to keep a decoder busy or to fill the memory ends it.
fn first_picture(file: &Path) -> Result<(), String> {
    use std::io::Write;
    for (what, most) in [(libc::RLIMIT_CPU, 20), (libc::RLIMIT_AS, 4 << 30)] {
        let limit = libc::rlimit {
            rlim_cur: most,
            rlim_max: most,
        };
        // SAFETY: reads the one structure it is given.
        unsafe { libc::setrlimit(what, &raw const limit) };
    }
    if let Err(e) = sandbox::only(file) {
        log::warn!("it can read all of your files, as other programs do: no Landlock ({e})");
    }
    let mut decoder = Decoder::open(file, None, Who::Any)?;
    let picture = decoder.next_picture()?;
    let png = picture.png(decoder.info().pixel_aspect)?;
    std::io::stdout()
        .write_all(&png)
        .map_err(|e| format!("write the picture: {e}"))
}

/// Play until the compositor goes, or fail with a reason for the log.
pub fn run(options: Options) -> Result<(), String> {
    let mut desktop = Desktop::connect(options.layer)?;
    let control = (options.socket.as_deref())
        .map(Control::listen)
        .transpose()?;
    let card = desktop.state.card();
    if let Err(e) = sandbox::only(&options.file) {
        log::warn!("it can read all of your files, as other programs do: no Landlock ({e})");
    }
    let (speed, wanted) = (options.speed, options.wanted);
    let moving = if wanted == Wanted::Pause { 0.0 } else { speed };
    let mut player = Player {
        options,
        card,
        as_coded: false,
        decoder: None,
        info: None,
        shown: None,
        next: None,
        clock: Clock::new(now(), Duration::ZERO, moving),
        moment: None,
        wanted,
        speed,
        unseen: None,
        still: None,
        counts: Counts::default(),
    };
    desktop.state.hide(wanted == Wanted::Hide);
    player.open(&mut desktop)?;
    loop {
        let wait = player.turn(&mut desktop)?;
        player.counts.wakeups += 1;
        let spoken = control.as_ref().map(Control::fd);
        let quiet = wait.filter(|w| *w <= SOON);
        if let Some(w) = quiet {
            desktop.send()?;
            std::thread::sleep(w);
        }
        let wait = if quiet.is_some() {
            Some(Duration::ZERO)
        } else {
            wait
        };
        if desktop.listen(wait, spoken)?
            && let Some(control) = &control
        {
            control.answer(|word| player.obey(word, &mut desktop));
        }
    }
}

impl Player {
    fn open(&mut self, desktop: &mut Desktop) -> Result<(), String> {
        let at = self.next.as_ref().or(self.shown.as_ref()).map(|p| p.at);
        let mut who = self.options.who;
        loop {
            let card = self.card.as_deref();
            let mut decoder = Decoder::open(&self.options.file, card, who)?;
            let first = match at {
                Some(at) => decoder.go_to(at),
                None => decoder.next_picture(),
            };
            let first = match first {
                Ok(first) => first,
                // Some files are refused only when the first picture is decoded.
                Err(why) if decoder.info().hardware && who == Who::Any && self.card.is_some() => {
                    log::info!("the graphics card does not decode this video ({why})");
                    self.card = None;
                    who = Who::Any;
                    continue;
                }
                Err(why) => return Err(why),
            };
            let info = decoder.info().clone();
            let first = if info.hardware && !self.as_coded && !desktop.state.shows(info.colours) {
                match decoder.use_rgb(first) {
                    Ok(first) => first,
                    Err(why) => {
                        log::warn!(
                            "the colours may be a little off: the compositor cannot be told how they are coded, and the graphics card does not change them ({why})"
                        );
                        self.as_coded = true;
                        continue;
                    }
                }
            } else {
                first
            };
            if self.info.as_ref() != Some(&info) {
                log::info!("{info:?}, in RGB: {}", first.rgb);
            }
            self.info = Some(info);
            self.decoder = Some(decoder);
            desktop.state.new_decoder();
            self.next = Some(Rc::new(first));
            return Ok(());
        }
    }

    fn close(&mut self) {
        log::debug!("nothing moves: the decoder goes");
        // The next picture is known by its time, and decoded again.
        self.decoder = None;
    }

    /// Nothing moves since `since`. Nothing runs down either, but for the decoder's own time.
    fn rest(&mut self, now: Duration, since: Duration) -> Option<Duration> {
        self.decoder.as_ref()?;
        let left = (since + KEEP_DECODER).saturating_sub(now);
        if left.is_zero() {
            self.close();
            return None;
        }
        Some(left)
    }

    /// Do what is due. Returns how long nothing is.
    fn turn(&mut self, desktop: &mut Desktop) -> Result<Option<Duration>, String> {
        let now = now();
        let look_again = self.clock.step(now);
        if look_again.is_some() {
            self.moment = None;
        }
        if !desktop.state.wants_picture() {
            let since = *self.unseen.get_or_insert(now);
            return Ok(self.rest(now, since));
        }
        if let Some(since) = self.unseen.take()
            && (now.saturating_sub(since) > BLINK || self.shown.is_none())
        {
            if self.decoder.is_none() {
                self.open(desktop)?;
            }
            self.moment = None;
            // A picture for the screens that have none, then on from there.
            if let Some(next) = &self.next {
                self.clock.go_on(crate::now(), next.at);
            }
        }
        if self.shown.is_none()
            && let Some(first) = &self.next
        {
            self.clock.go_on(now, first.at);
        }
        let Some(mut next) = self.next.clone() else {
            return Err("no picture".to_string());
        };
        let Some(due) = self.clock.due(next.at) else {
            // Paused. A screen that came or changed still gets the picture, and no other: each
            // one would be answered with a request for the next.
            if desktop.state.has_empty_screen() {
                self.put(desktop, &self.shown.clone().unwrap_or(next))?;
            }
            let since = *self.still.get_or_insert(now);
            return Ok(self.rest(now, since));
        };
        self.still = None;
        if self.decoder.is_none() {
            self.open(desktop)?;
            next = self.next.clone().ok_or("no picture")?;
        }
        // Kept once it is chosen: news of the screen's refreshes would move it by a little each
        // time, and each move is one more wake-up.
        let moment = *self
            .moment
            .get_or_insert_with(|| desktop.state.beat.moment(due));
        if moment > now {
            let until = look_again.map_or(moment, |t| t.min(moment));
            return Ok(Some(until - now));
        }
        // Behind by more than it may be. A screen that is slower than the video cannot show them
        // all: those are decoded and not shown. Anything else that is late, a decoder too slow
        // above all, makes the video slower and loses no picture: there is no sound to follow.
        let lasts = self.lasts();
        let slack = lasts * LAG;
        let behind = |clock: &Clock, at| clock.due(at).is_some_and(|due| now > due + slack);
        let mut skip = desktop.state.beat.pictures_between(lasts);
        while skip > 0 && behind(&self.clock, next.at) {
            skip -= 1;
            next = Rc::new(self.decode()?);
        }
        if behind(&self.clock, next.at) {
            self.counts.late += 1;
            self.clock.go_on(now, next.at);
        }
        // Shown before the next one is decoded: that reads this one, and until it has, the card
        // does not call this one finished.
        self.put(desktop, &next)?;
        desktop.send()?;
        self.next = Some(Rc::new(self.decode()?));
        self.moment = None;
        if let Some(due) = self.next.as_ref().and_then(|p| self.clock.due(p.at)) {
            self.moment = Some(desktop.state.beat.moment(due));
        }
        let now = crate::now();
        let until = [self.moment, look_again].into_iter().flatten().min();
        Ok(until.map(|t| t.saturating_sub(now)))
    }

    /// How long a picture is on the screen.
    fn lasts(&self) -> Duration {
        let rate = self
            .info
            .as_ref()
            .map_or(0.0, |i| i.frames_per_second * self.speed);
        Duration::from_secs_f64(1.0 / rate.clamp(1.0, 1000.0))
    }

    fn decode(&mut self) -> Result<Picture, String> {
        self.decoder.as_mut().ok_or("no decoder")?.next_picture()
    }

    fn put(&mut self, desktop: &mut Desktop, picture: &Rc<Picture>) -> Result<(), String> {
        let Some(info) = &self.info else {
            return Ok(());
        };
        picture.finish();
        if desktop.state.show(picture, info)? > 0 {
            self.counts.shown += 1;
            self.shown = Some(picture.clone());
        }
        Ok(())
    }

    fn obey(&mut self, word: Word, desktop: &mut Desktop) -> String {
        let now = now();
        self.moment = None;
        match word {
            Word::Play => {
                if self.wanted == Wanted::Hide {
                    desktop.state.hide(false);
                    self.clock.set_speed(now, self.speed, false);
                } else if self.wanted == Wanted::Pause {
                    self.clock.set_speed(now, self.speed, true);
                }
                self.wanted = Wanted::Play;
            }
            Word::Pause => {
                desktop.state.hide(false);
                if self.wanted != Wanted::Pause {
                    self.clock.set_speed(now, 0.0, self.wanted == Wanted::Play);
                }
                self.wanted = Wanted::Pause;
            }
            Word::Hide => {
                desktop.state.hide(true);
                self.wanted = Wanted::Hide;
            }
            Word::Speed(speed) => {
                self.speed = speed;
                if self.wanted == Wanted::Play {
                    self.clock.set_speed(now, speed, false);
                }
            }
            Word::Status => {}
        }
        self.status(desktop)
    }

    fn status(&self, desktop: &Desktop) -> String {
        let info = self.info.as_ref();
        serde_json::json!({
            "file": self.options.file.to_string_lossy(),
            "state": match self.wanted {
                Wanted::Play => "play",
                Wanted::Pause => "pause",
                Wanted::Hide => "hide",
            },
            "speed": self.speed,
            "hardware": info.is_some_and(|i| i.hardware),
            "codec": info.map(|i| i.codec.clone()),
            "width": info.map(|i| i.width),
            "height": info.map(|i| i.height),
            "frames_per_second": info.map(|i| i.frames_per_second),
            "decoding": self.decoder.is_some(),
            "seen": self.unseen.is_none(),
            "screens": desktop.state.screens(),
            "shown": self.counts.shown,
            "late": self.counts.late,
            "wakeups": self.counts.wakeups,
        })
        .to_string()
    }
}

/// See [`main`]. `--hardware-only` is for measuring.
pub fn options(args: impl Iterator<Item = std::ffi::OsString>) -> Result<Options, String> {
    let mut args = args;
    let mut options = Options {
        file: PathBuf::new(),
        socket: None,
        speed: 1.0,
        wanted: Wanted::Play,
        who: Who::Any,
        layer: Layer::Bottom,
    };
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .ok_or(format!("{} needs a value", arg.to_string_lossy()))
        };
        match arg.to_str() {
            Some("--socket") => options.socket = Some(value()?.into()),
            Some("--speed") => {
                options.speed = value()?
                    .to_str()
                    .and_then(control::speed)
                    .ok_or("--speed takes a number from 0.01 to 100")?;
            }
            Some("--state") => {
                options.wanted = match value()?.to_str() {
                    Some("play") => Wanted::Play,
                    Some("pause") => Wanted::Pause,
                    Some("hide") => Wanted::Hide,
                    _ => return Err("--state takes play, pause or hide".to_string()),
                };
            }
            Some("--layer") => {
                options.layer = match value()?.to_str() {
                    Some("background") => Layer::Background,
                    Some("bottom") => Layer::Bottom,
                    _ => return Err("--layer takes background or bottom".to_string()),
                };
            }
            Some("--hardware-only") => options.who = Who::Hardware,
            Some("--") => options.file = value()?.into(),
            _ => options.file = arg.into(),
        }
    }
    if options.file == Path::new("") {
        return Err("no file".to_string());
    }
    Ok(options)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(words: &[&str]) -> Result<Options, String> {
        options(words.iter().map(std::ffi::OsString::from))
    }

    #[test]
    fn it_starts_as_its_unit_says() {
        let words = [
            "--socket",
            "/s",
            "--speed",
            "0.5",
            "--state",
            "pause",
            "--layer",
            "background",
            "--",
            "--a b.mp4",
        ];
        let o = read(&words).unwrap();
        assert_eq!(o.file, Path::new("--a b.mp4"));
        assert_eq!(o.socket.as_deref(), Some(Path::new("/s")));
        assert_eq!((o.speed, o.wanted), (0.5, Wanted::Pause));
        assert_eq!(o.layer, Layer::Background);
        let plain = read(&["a.mp4"]).unwrap();
        assert_eq!((plain.wanted, plain.layer), (Wanted::Play, Layer::Bottom));
        for wrong in [
            &["--speed", "0", "a"][..],
            &["--state", "x", "a"],
            &["--layer", "top", "a"],
            &["--speed"],
            &[],
        ] {
            assert!(read(wrong).is_err(), "{wrong:?}");
        }
    }
}
