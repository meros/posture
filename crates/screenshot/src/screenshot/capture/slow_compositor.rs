//! A compositor with one screen of 2 x 2 pixels that takes its time, or never
//! gives a picture at all.

use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use wayland_client::Connection;
use wayland_protocols::ext::image_capture_source::v1::server::{
    ext_image_capture_source_v1::ExtImageCaptureSourceV1,
    ext_output_image_capture_source_manager_v1::{
        self as sources, ExtOutputImageCaptureSourceManagerV1,
    },
};
use wayland_protocols::ext::image_copy_capture::v1::server::{
    ext_image_copy_capture_frame_v1::{self as frame, ExtImageCopyCaptureFrameV1},
    ext_image_copy_capture_manager_v1::{self as manager, ExtImageCopyCaptureManagerV1},
    ext_image_copy_capture_session_v1::{self as session, ExtImageCopyCaptureSessionV1},
};
use wayland_server::backend::{ClientData, ClientId, DisconnectReason};
use wayland_server::protocol::{wl_buffer, wl_output, wl_shm, wl_shm_pool};
use wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource,
};

pub const SCREEN: &str = "SLOW-1";

struct Compositor {
    /// How long it takes to give a picture. `None`: it never does.
    takes: Option<Duration>,
    asked: Option<(Instant, ExtImageCopyCaptureFrameV1)>,
}

struct Alone;

impl ClientData for Alone {
    fn initialized(&self, _: ClientId) {}
    fn disconnected(&self, _: ClientId, _: DisconnectReason) {}
}

/// A connection to a new compositor, which runs until the connection closes.
pub fn start(takes: Option<Duration>) -> Connection {
    let (ours, theirs) = UnixStream::pair().expect("a socket");
    std::thread::spawn(move || {
        let mut display = Display::<Compositor>::new().expect("a display");
        let mut handle = display.handle();
        handle.create_global::<Compositor, wl_shm::WlShm, ()>(1, ());
        handle.create_global::<Compositor, wl_output::WlOutput, ()>(4, ());
        handle.create_global::<Compositor, ExtOutputImageCaptureSourceManagerV1, ()>(1, ());
        handle.create_global::<Compositor, ExtImageCopyCaptureManagerV1, ()>(1, ());
        let client = handle
            .insert_client(theirs, Arc::new(Alone))
            .expect("a client");
        let mut state = Compositor { takes, asked: None };
        while client.get_credentials(&handle).is_ok() {
            let _ = display.dispatch_clients(&mut state);
            if let (Some(takes), Some((since, _))) = (state.takes, &state.asked)
                && since.elapsed() >= takes
                && let Some((_, frame)) = state.asked.take()
            {
                frame.ready();
            }
            let _ = display.flush_clients();
            std::thread::sleep(Duration::from_millis(2));
        }
    });
    Connection::from_socket(ours).expect("a connection")
}

/// A global that a client binds without hearing anything back.
macro_rules! silent_global {
    ($($interface:ty),*) => {$(
        impl GlobalDispatch<$interface, ()> for Compositor {
            fn bind(
                _: &mut Self,
                _: &DisplayHandle,
                _: &Client,
                new: New<$interface>,
                _: &(),
                init: &mut DataInit<'_, Self>,
            ) {
                init.init(new, ());
            }
        }
    )*};
}
silent_global!(
    wl_shm::WlShm,
    ExtOutputImageCaptureSourceManagerV1,
    ExtImageCopyCaptureManagerV1
);

impl GlobalDispatch<wl_output::WlOutput, ()> for Compositor {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        new: New<wl_output::WlOutput>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        let output = init.init(new, ());
        output.name(SCREEN.into());
        output.done();
    }
}

/// What a client may ask of one interface.
macro_rules! answers {
    ($interface:ty, |$state:ident, $me:ident, $request:ident, $init:ident| $body:block) => {
        impl Dispatch<$interface, ()> for Compositor {
            fn request(
                $state: &mut Self,
                _: &Client,
                $me: &$interface,
                $request: <$interface as Resource>::Request,
                _: &(),
                _: &DisplayHandle,
                $init: &mut DataInit<'_, Self>,
            ) $body
        }
    };
}

answers!(wl_output::WlOutput, |_state, _me, _request, _init| {});
answers!(wl_buffer::WlBuffer, |_state, _me, _request, _init| {});
answers!(ExtImageCaptureSourceV1, |_state, _me, _request, _init| {});
answers!(wl_shm::WlShm, |_state, _me, request, init| {
    if let wl_shm::Request::CreatePool { id, .. } = request {
        init.init(id, ());
    }
});
answers!(wl_shm_pool::WlShmPool, |_state, _me, request, init| {
    if let wl_shm_pool::Request::CreateBuffer { id, .. } = request {
        init.init(id, ());
    }
});
answers!(
    ExtOutputImageCaptureSourceManagerV1,
    |_state, _me, request, init| {
        if let sources::Request::CreateSource { source, .. } = request {
            init.init(source, ());
        }
    }
);
answers!(
    ExtImageCopyCaptureManagerV1,
    |_state, _me, request, init| {
        if let manager::Request::CreateSession { session, .. } = request {
            let session = init.init(session, ());
            session.buffer_size(2, 2);
            session.shm_format(wl_shm::Format::Xrgb8888);
            session.done();
        }
    }
);
answers!(
    ExtImageCopyCaptureSessionV1,
    |_state, _me, request, init| {
        if let session::Request::CreateFrame { frame } = request {
            init.init(frame, ());
        }
    }
);
answers!(ExtImageCopyCaptureFrameV1, |state, me, request, _init| {
    if let frame::Request::Capture = request {
        state.asked = Some((Instant::now(), me.clone()));
    }
});
