pub type ReadFn = Box<dyn Fn(&str) -> Result<Vec<u8>, String>>;

pub type WriteFn = Box<dyn FnMut(&str, &[u8]) -> Result<(), String>>;

pub type PickFn = Box<dyn FnMut(&str) -> Option<String>>;

/// `(purpose, request id)`. The host shows a picker and later pushes an [`InboxEvent`]
/// carrying that same id. Completing a cancelled or unknown id does nothing: the file is
/// not applied to whichever document happens to be active.
pub type OpenAsyncFn = Box<dyn FnMut(&str, u64)>;

pub type DownloadFn = Box<dyn FnMut(&str, &[u8])>;

/// [`Services::host_save`]: `(file name, bytes, save_as)`. An error means the page didn't get
/// the file, and the save failed.
pub type HostSaveFn = Box<dyn FnMut(&str, &[u8], bool) -> Result<(), String>>;

/// A file the host finished reading for the request `id` from [`SlideApp::begin_external_file`].
#[derive(Clone, Debug)]
pub struct InboxFile {
    /// Cancellation identity. A file whose id was cancelled, or never started, is ignored.
    pub id: u64,
    pub name: String,
    pub bytes: Vec<u8>,
}

/// What the host delivers through [`Inbox`] after an asynchronous read.
#[derive(Clone, Debug)]
pub enum InboxEvent {
    File(InboxFile),
    /// The picker was dismissed or the file could not be read. `id` will not be applied.
    Cancelled {
        id: u64,
    },
}

/// Files delivered asynchronously by the host (web file picker, dropped files).
pub type Inbox = std::sync::Arc<std::sync::Mutex<Vec<InboxEvent>>>;

/// Where a host wants the Presenter View window: its outer top-left corner.
///
/// `physical` is in physical pixels of the virtual desktop — the only
/// unit that names the same point on every display. Egui screen points
/// do not: a point value is converted back to pixels with the
/// pixels-per-point of whichever window happens to receive it, so a
/// points value computed for a 150%-scaled second display lands at the
/// wrong pixel (possibly on the wrong display) when the window is
/// created on a 100%-scaled primary. The presenter window therefore
/// corrects itself once, inside its own viewport, where its own
/// pixels-per-point is known: `physical / ppp` sent as an
/// `OuterPosition` lands on exactly `physical` pixels regardless of
/// which display the window was created on or either display's scale.
///
/// `approx_points` is the same corner expressed in the target
/// display's own points. It only seeds the window builder so the
/// window is born near its target instead of flashing on the default
/// display for a frame; the physical correction above is what makes
/// the landing exact.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PresenterPlacement {
    pub physical: egui::Pos2,
    pub approx_points: egui::Pos2,
}

/// Platform services injected by the host (desktop or web).
#[derive(Default)]
pub struct Services {
    /// Browser-owned presenter popup; absent on native hosts.
    pub presenter: Option<Box<dyn crate::presenter::Host>>,
    /// Open-file dialog for a purpose (`open`, `picture`, `audio`, `video`) → path.
    pub pick_open: Option<PickFn>,
    /// Save dialog with a suggested name → path.
    pub pick_save: Option<PickFn>,
    pub read: Option<ReadFn>,
    pub write: Option<WriteFn>,
    /// Asynchronous open dialog (web). The callback receives the purpose and the request id
    /// from [`SlideApp::begin_external_file`]; the chosen file arrives through `inbox`.
    pub open_async: Option<OpenAsyncFn>,
    /// Hand bytes to the user as a named file (browser download).
    pub download: Option<DownloadFn>,
    /// Web, framed by a page that keeps the files (`?host=parent`): Save and Save As hand the
    /// presentation to that page instead of downloading it, with whether it is a new file
    /// ([`HostSaveFn`]). Save writes a presentation the page sent back under its own name and
    /// format, as the desktop app writes back to the file it opened; a presentation the page
    /// never sent (an untitled one, a repaired copy) goes as a new `.deckcraft` file, as Save
    /// suggests on the desktop. Save As (.pptx or .deckcraft) is always a new file. Either way the
    /// presentation is then that file, and the next Save goes to it. Exports and Print still go
    /// through `download`, which the host also points at the page: they are copies.
    pub host_save: Option<HostSaveFn>,
    pub inbox: Option<Inbox>,
    /// Image on the system clipboard (PNG bytes), when the host can read one.
    pub clipboard_image: Option<Box<dyn FnMut() -> Option<Vec<u8>>>>,
    /// HTML on the system clipboard (Pages, Keynote, and other apps that write `public.html`).
    pub clipboard_html: Option<Box<dyn FnMut() -> Option<String>>>,
    /// Put HTML and its plain-text alternative on the system clipboard. `true` when it landed.
    pub clipboard_set_html: Option<Box<dyn FnMut(&str, &str) -> bool>>,
    /// Audio output for media playback (cpal on desktop); without one media plays silently.
    pub audio_out: Option<Box<dyn deckcraft_media::AudioOut>>,
    /// How many displays are connected, when the host can tell: Presenter View needs a second.
    pub displays: Option<Box<dyn FnMut() -> Option<usize>>>,
    /// Where the host wants the Presenter View window placed, asked once when a
    /// show starts. Hosts that arrange the displays themselves (presenter
    /// console on one screen, the audience picture on another) answer with the
    /// target placement; `None` — and hosts that never install the service —
    /// keep the platform's default placement for the window.
    pub presenter_pos: Option<Box<dyn FnMut() -> Option<PresenterPlacement>>>,
    /// The host owns the root window's fullscreen state: it sends
    /// `ViewportCommand::Fullscreen` itself, timed to its own first-frame
    /// presentation, so the show must send neither the enter command at
    /// `begin_show` nor the exit command when it finishes. A second enter
    /// command while the host's native resize is still in flight (the
    /// viewport flag not yet updated) restarts that resize and flashes.
    /// Hosts that never set it — including the standalone app — keep the
    /// show sending both commands exactly as it always has.
    pub host_owns_fullscreen: bool,
    /// The host presents the show in its own separate window
    /// (this viewport) and its main window stays untouched:
    /// `SlideApp::ui`/`logic` admit this viewport beside the
    /// root, and the guest installs no interface fonts,
    /// theme or zoom of its own (the shared context keeps
    /// the host's, so the host window never restyles under
    /// the show). The slide itself is a rendered texture;
    /// show chrome and the presenter window read in the
    /// host's fonts. `None` — the standalone app — keeps
    /// the root-only admission and the guest's own setup.
    pub host_show_viewport: Option<egui::ViewportId>,
    /// The interface language for the editing surface (ribbon, panes, dialogs, menus,
    /// status bar), chosen by the host when it builds the app. Not a callback: the
    /// language is fixed for the life of the app, so a host that follows its own UI
    /// language reads it at open time. Hosts that never set it — including the
    /// standalone app — get the default, English, and the surface renders exactly as
    /// it always has. The slide-show and presenter surfaces do not read this.
    pub ui_locale: crate::i18n::UiLocale,
}
