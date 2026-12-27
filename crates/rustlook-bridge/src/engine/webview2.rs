//! WebView2 as the web engine (Windows).
//!
//! The WebView lives in a plain top-level window on a thread of its own, with a user data
//! folder that belongs to Rustlook. DevTools commands go through WebView2's native
//! `CallDevToolsProtocolMethod`, so no debugging port is opened at all.
//!
//! The window is hidden unless the user has to sign in. The WebView inside stays "visible",
//! so the page is not throttled while its window is hidden.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::Mutex;
use tokio::sync::mpsc::UnboundedSender;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2Controller,
    ICoreWebView2Environment, ICoreWebView2EnvironmentOptions,
};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    DevToolsProtocolEventReceivedEventHandler, take_pwstr,
};
use windows::Win32::Foundation::{
    CloseHandle, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetMessageW, IsWindowVisible, MSG, PM_REMOVE, PeekMessageW, PostMessageW, PostQuitMessage,
    RegisterClassW, SW_HIDE, SW_SHOW, SetForegroundWindow, ShowWindow, TranslateMessage,
    WINDOW_EX_STYLE, WM_APP, WM_CLOSE, WM_SIZE, WNDCLASSW, WS_OVERLAPPEDWINDOW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

use crate::cdp::{CdpChannel, CdpCommand, CdpEvent};
use crate::engine::{BoxFuture, Engine, OpenedPage, delete_profile};
use crate::error::BridgeError;

const WINDOW_CLASS: PCWSTR = w!("RustlookWebView");
const WINDOW_TITLE: PCWSTR = w!("Rustlook - Sign in to Microsoft 365");
/// Posted to the window to make the UI thread look at its request queue.
const WM_DRAIN: u32 = WM_APP;
const WINDOW_WIDTH: i32 = 1100;
const WINDOW_HEIGHT: i32 = 800;
const START_TIMEOUT: Duration = Duration::from_secs(30);
/// How many times a WebView2 that is not ready in time is started.
const START_ATTEMPTS: u32 = 2;
const STOP_TIMEOUT: Duration = Duration::from_secs(10);
/// How long the browser process gets to write its profile and exit once the WebView is closed.
const BROWSER_EXIT_TIMEOUT: Duration = Duration::from_secs(8);

/// The page is the backend: it must keep answering while its window is hidden.
const BROWSER_ARGUMENTS: &str = "--disable-background-timer-throttling \
    --disable-renderer-backgrounding --disable-backgrounding-occluded-windows";

/// The protocol events passed on to channels opened with events. WebView2 needs one
/// subscription per event name.
const FORWARDED_EVENTS: [&str; 12] = [
    "Page.frameNavigated",
    "Page.loadEventFired",
    "Network.requestWillBeSent",
    "Network.requestWillBeSentExtraInfo",
    "Network.responseReceived",
    "Network.loadingFinished",
    "Network.loadingFailed",
    "Network.webSocketCreated",
    "Network.webSocketClosed",
    "Network.webSocketFrameSent",
    "Network.webSocketFrameReceived",
    "Network.eventSourceMessageReceived",
];

/// How to start WebView2.
#[derive(Debug, Clone)]
pub struct WebView2Config {
    /// Rustlook's own WebView2 user data folder.
    pub user_data_dir: PathBuf,
    /// The page the WebView opens on.
    pub start_url: String,
    /// Whether it may sign in by itself with the account of Windows.
    pub os_sign_in: bool,
}

/// What the other threads ask of the UI thread.
enum UiRequest {
    Call(CdpCommand),
    Subscribe(UnboundedSender<CdpEvent>),
    Show,
    Hide,
    Stop,
}

/// The handle other threads keep on the UI thread.
struct Host {
    requests: mpsc::Sender<UiRequest>,
    /// The raw `HWND` of the host window, to wake its message loop.
    window: isize,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Host {
    fn alive(&self) -> bool {
        self.thread
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
    }

    fn send(&self, request: UiRequest) -> Result<(), BridgeError> {
        self.requests
            .send(request)
            .map_err(|_| BridgeError::NoEngine("the WebView2 thread stopped".into()))?;
        wake(self.window);
        Ok(())
    }
}

fn wake(window: isize) {
    // SAFETY: posting a message to a window handle is sound even when the window is gone:
    // the call then fails and the error is ignored.
    unsafe {
        let _ = PostMessageW(Some(HWND(window as *mut _)), WM_DRAIN, WPARAM(0), LPARAM(0));
    }
}

/// WebView2 hosted by Rustlook.
pub struct WebView2Engine {
    config: WebView2Config,
    host: Mutex<Option<Host>>,
}

impl WebView2Engine {
    pub fn new(config: WebView2Config) -> Self {
        WebView2Engine {
            config,
            host: Mutex::new(None),
        }
    }

    async fn start_locked(&self, slot: &mut Option<Host>) -> Result<(), BridgeError> {
        if slot.as_ref().is_some_and(Host::alive) {
            return Ok(());
        }
        *slot = None;
        std::fs::create_dir_all(&self.config.user_data_dir).map_err(|error| {
            BridgeError::NoEngine(format!(
                "cannot create the WebView2 data folder {}: {error}",
                self.config.user_data_dir.display()
            ))
        })?;
        for attempt in 1..=START_ATTEMPTS {
            if let Some(host) = self.start_host().await? {
                *slot = Some(host);
                return Ok(());
            }
            tracing::warn!(attempt, "WebView2 did not start in time");
        }
        Err(BridgeError::NoEngine(
            "WebView2 did not start in time".into(),
        ))
    }

    /// Starts WebView2 on a thread of its own. `None` when it is not ready in time: should it
    /// be ready later, its thread closes it.
    async fn start_host(&self) -> Result<Option<Host>, BridgeError> {
        let (requests, receiver) = mpsc::channel();
        let (ready_sender, ready) = tokio::sync::oneshot::channel::<Result<isize, String>>();
        let config = self.config.clone();
        let thread = std::thread::Builder::new()
            .name("rustlook-webview2".into())
            .spawn(move || run(config, receiver, ready_sender))
            .map_err(|error| BridgeError::NoEngine(format!("no WebView2 thread: {error}")))?;
        let Ok(ready) = tokio::time::timeout(START_TIMEOUT, ready).await else {
            return Ok(None);
        };
        let window = ready
            .map_err(|_| BridgeError::NoEngine("the WebView2 thread stopped".into()))?
            .map_err(BridgeError::NoEngine)?;
        Ok(Some(Host {
            requests,
            window,
            thread: Some(thread),
        }))
    }

    async fn request(&self, request: UiRequest) -> Result<(), BridgeError> {
        let mut slot = self.host.lock().await;
        self.start_locked(&mut slot).await?;
        slot.as_ref().expect("started above").send(request)
    }
}

impl Engine for WebView2Engine {
    fn start(&self) -> BoxFuture<'_, Result<(), BridgeError>> {
        Box::pin(async move {
            let mut slot = self.host.lock().await;
            self.start_locked(&mut slot).await
        })
    }

    fn open_page(&self, with_events: bool) -> BoxFuture<'_, Result<OpenedPage, BridgeError>> {
        Box::pin(async move {
            let mut slot = self.host.lock().await;
            self.start_locked(&mut slot).await?;
            let host = slot.as_ref().expect("started above");
            let endpoints = CdpChannel::endpoints(with_events);
            if let Some(sink) = endpoints.event_sink {
                host.send(UiRequest::Subscribe(sink))?;
            }
            let requests = host.requests.clone();
            let window = host.window;
            let mut commands = endpoints.commands;
            tokio::spawn(async move {
                while let Some(command) = commands.recv().await {
                    if let Err(mpsc::SendError(UiRequest::Call(command))) =
                        requests.send(UiRequest::Call(command))
                    {
                        command.respond(Err(BridgeError::protocol("the WebView2 thread stopped")));
                        break;
                    }
                    wake(window);
                }
            });
            Ok((endpoints.channel, endpoints.events))
        })
    }

    fn show(&self) -> BoxFuture<'_, Result<(), BridgeError>> {
        Box::pin(self.request(UiRequest::Show))
    }

    fn hide(&self) -> BoxFuture<'_, Result<(), BridgeError>> {
        Box::pin(self.request(UiRequest::Hide))
    }

    fn is_shown(&self) -> BoxFuture<'_, bool> {
        Box::pin(async move {
            let slot = self.host.lock().await;
            slot.as_ref()
                .filter(|host| host.alive())
                // SAFETY: only asks about a window handle, which any thread may do; a handle
                // that is gone is not visible.
                .is_some_and(|host| unsafe {
                    IsWindowVisible(HWND(host.window as *mut _)).as_bool()
                })
        })
    }

    fn is_running(&self) -> BoxFuture<'_, bool> {
        Box::pin(async move { self.host.lock().await.as_ref().is_some_and(Host::alive) })
    }

    /// WebView2 drops session cookies when its browser process exits, and neither a crash
    /// mark in the profile nor `--restore-last-session` changes that (tried in CI). A
    /// sign-in that may persist, or Windows single sign-on, still comes back by itself.
    fn keeps_session_cookies(&self) -> bool {
        false
    }

    fn stop(&self) -> BoxFuture<'_, Result<(), BridgeError>> {
        Box::pin(async move {
            let Some(mut host) = self.host.lock().await.take() else {
                return Ok(());
            };
            let _ = host.send(UiRequest::Stop);
            if let Some(thread) = host.thread.take() {
                let joined = tokio::task::spawn_blocking(move || thread.join());
                if tokio::time::timeout(STOP_TIMEOUT, joined).await.is_err() {
                    tracing::warn!("the WebView2 thread did not stop in time");
                }
            }
            Ok(())
        })
    }

    fn forget(&self) -> BoxFuture<'_, Result<(), BridgeError>> {
        Box::pin(async move {
            self.stop().await?;
            delete_profile(&self.config.user_data_dir).await
        })
    }
}

impl Drop for WebView2Engine {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.host.try_lock()
            && let Some(host) = slot.take()
        {
            let _ = host.send(UiRequest::Stop);
        }
    }
}

// ---------------------------------------------------------------------------------------
// Everything below runs on the UI thread.
// ---------------------------------------------------------------------------------------

struct Ui {
    window: HWND,
    controller: ICoreWebView2Controller,
    webview: ICoreWebView2,
    requests: mpsc::Receiver<UiRequest>,
    subscribers: RefCell<Vec<UnboundedSender<CdpEvent>>>,
    /// The browser process behind the WebView, to wait for its exit. `None` when it could
    /// not be opened.
    browser: Option<HANDLE>,
}

thread_local! {
    static UI: RefCell<Option<Rc<Ui>>> = const { RefCell::new(None) };
}

fn ui() -> Option<Rc<Ui>> {
    UI.with(|slot| slot.borrow().clone())
}

fn run(
    config: WebView2Config,
    requests: mpsc::Receiver<UiRequest>,
    ready: tokio::sync::oneshot::Sender<Result<isize, String>>,
) {
    // SAFETY: plain COM initialization of this thread, undone by CoUninitialize below.
    if let Err(error) = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok() {
        let _ = ready.send(Err(format!("COM: {error}")));
        return;
    }
    match build(&config, requests) {
        Ok(ui) => {
            let window = ui.window;
            UI.with(|slot| *slot.borrow_mut() = Some(ui));
            // Nobody waits any more when it took too long: it is closed at once.
            if ready.send(Ok(window.0 as isize)).is_ok() {
                message_loop();
            }
            // Closing the WebView closes its browser processes.
            if let Some(ui) = UI.with(|slot| slot.borrow_mut().take()) {
                let browser = ui.browser;
                // SAFETY: COM calls on the thread that created the objects.
                unsafe {
                    let _ = ui.controller.Close();
                    let _ = DestroyWindow(ui.window);
                }
                drop(ui);
                if let Some(browser) = browser {
                    wait_for_exit(browser);
                }
            }
        }
        Err(reason) => {
            let _ = ready.send(Err(reason));
        }
    }
    // SAFETY: pairs with the successful CoInitializeEx above.
    unsafe { CoUninitialize() };
}

/// Waits until the browser process is gone. It exits on its own once its last WebView is
/// closed, and writes its profile on the way out: the engine only counts as stopped, and
/// the profile is only safe to start again, after that.
fn wait_for_exit(browser: HANDLE) {
    let deadline = std::time::Instant::now() + BROWSER_EXIT_TIMEOUT;
    let mut message = MSG::default();
    loop {
        // SAFETY: `browser` is a process handle opened by `build` and closed below; the
        // message calls are those of the message loop of this thread.
        let exited = unsafe {
            // The close goes on through this thread: its messages keep being served.
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            WaitForSingleObject(browser, 50) == WAIT_OBJECT_0
        };
        if exited {
            break;
        }
        if std::time::Instant::now() >= deadline {
            tracing::warn!("the WebView2 browser process did not exit in time");
            break;
        }
    }
    // SAFETY: the handle was opened by `build` and is not used after this.
    unsafe {
        let _ = CloseHandle(browser);
    }
}

fn message_loop() {
    let mut message = MSG::default();
    // SAFETY: the standard Win32 message loop of this thread.
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn build(config: &WebView2Config, requests: mpsc::Receiver<UiRequest>) -> Result<Rc<Ui>, String> {
    let window = create_window().map_err(|error| format!("window: {error}"))?;
    let environment = create_environment(config)?;
    let controller = create_controller(&environment, window)
        .map_err(|error| format!("WebView2 controller: {error}"))?;
    // SAFETY: COM calls on the thread that created the objects.
    let webview =
        unsafe { controller.CoreWebView2() }.map_err(|error| format!("WebView2: {error}"))?;
    fit(window, &controller);
    // SAFETY: as above.
    unsafe {
        controller
            .SetIsVisible(true)
            .map_err(|error| format!("WebView2: {error}"))?;
    }
    forward_events(&webview).map_err(|error| format!("WebView2 events: {error}"))?;
    let mut browser_process = 0u32;
    // SAFETY: as above, with a valid out pointer; then a plain handle on that process, with
    // the right to wait for it and nothing else.
    let browser = unsafe {
        webview
            .BrowserProcessId(&mut browser_process)
            .ok()
            .and_then(|()| OpenProcess(PROCESS_SYNCHRONIZE, false, browser_process).ok())
    };
    // SAFETY: as above.
    unsafe { webview.Navigate(&HSTRING::from(config.start_url.as_str())) }
        .map_err(|error| format!("WebView2 navigation: {error}"))?;
    Ok(Rc::new(Ui {
        window,
        controller,
        webview,
        requests,
        subscribers: RefCell::new(Vec::new()),
        browser,
    }))
}

fn create_window() -> windows::core::Result<HWND> {
    // SAFETY: registering a window class and creating a window with valid, static arguments.
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_procedure),
            hInstance: instance,
            lpszClassName: WINDOW_CLASS,
            ..Default::default()
        };
        // Fails harmlessly when the class exists from an earlier start.
        RegisterClassW(&class);
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            WINDOW_CLASS,
            WINDOW_TITLE,
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            WINDOW_WIDTH,
            WINDOW_HEIGHT,
            None,
            None,
            Some(instance),
            None,
        )
    }
}

fn environment_options(os_sign_in: bool) -> ICoreWebView2EnvironmentOptions {
    let options = CoreWebView2EnvironmentOptions::default();
    // SAFETY: setters of a freshly created options object.
    unsafe {
        options.set_additional_browser_arguments(BROWSER_ARGUMENTS.to_owned());
        // Single sign-on with the Windows account, as Edge does, where it is the one wanted.
        options.set_allow_single_sign_on_using_os_primary_account(os_sign_in);
    }
    options.into()
}

fn create_environment(config: &WebView2Config) -> Result<ICoreWebView2Environment, String> {
    let options = environment_options(config.os_sign_in);
    let folder = HSTRING::from(config.user_data_dir.as_os_str());
    let (sender, receiver) = mpsc::channel();
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| {
            // SAFETY: valid arguments; the handler outlives the call.
            unsafe {
                CreateCoreWebView2EnvironmentWithOptions(
                    PCWSTR::null(),
                    &folder,
                    &options,
                    &handler,
                )
            }
            .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |code, environment| {
            code?;
            let _ = sender.send(environment);
            Ok(())
        }),
    )
    .map_err(|error| {
        format!("the WebView2 runtime is missing or did not start ({error}); install it from https://developer.microsoft.com/microsoft-edge/webview2/")
    })?;
    receiver
        .recv()
        .ok()
        .flatten()
        .ok_or_else(|| "the WebView2 runtime returned no environment".to_owned())
}

fn create_controller(
    environment: &ICoreWebView2Environment,
    window: HWND,
) -> Result<ICoreWebView2Controller, String> {
    let (sender, receiver) = mpsc::channel();
    let creator = environment.clone();
    CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| {
            // SAFETY: `window` is a live window of this thread.
            unsafe { creator.CreateCoreWebView2Controller(window, &handler) }
                .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |code, controller| {
            code?;
            let _ = sender.send(controller);
            Ok(())
        }),
    )
    .map_err(|error| error.to_string())?;
    receiver
        .recv()
        .ok()
        .flatten()
        .ok_or_else(|| "no controller".to_owned())
}

fn forward_events(webview: &ICoreWebView2) -> windows::core::Result<()> {
    for name in FORWARDED_EVENTS {
        // SAFETY: COM calls on the thread that created the WebView.
        let receiver = unsafe { webview.GetDevToolsProtocolEventReceiver(&HSTRING::from(name)) }?;
        let handler =
            DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, arguments| {
                let (Some(arguments), Some(ui)) = (arguments, ui()) else {
                    return Ok(());
                };
                let mut subscribers = ui.subscribers.borrow_mut();
                subscribers.retain(|subscriber| !subscriber.is_closed());
                if subscribers.is_empty() {
                    return Ok(());
                }
                let mut parameters = PWSTR::null();
                // SAFETY: WebView2 fills the out pointer with a string that take_pwstr frees.
                unsafe { arguments.ParameterObjectAsJson(&mut parameters) }?;
                let event = CdpEvent::new(
                    name,
                    serde_json::from_str(&take_pwstr(parameters)).unwrap_or(Value::Null),
                );
                for subscriber in subscribers.iter() {
                    let _ = subscriber.send(event.clone());
                }
                Ok(())
            }));
        let mut token = 0;
        // SAFETY: as above.
        unsafe { receiver.add_DevToolsProtocolEventReceived(&handler, &mut token) }?;
    }
    Ok(())
}

fn fit(window: HWND, controller: &ICoreWebView2Controller) {
    let mut bounds = RECT::default();
    // SAFETY: `window` is a live window of this thread and `bounds` a valid out pointer.
    unsafe {
        if GetClientRect(window, &mut bounds).is_ok() {
            let _ = controller.SetBounds(bounds);
        }
    }
}

fn drain(ui: &Rc<Ui>) {
    while let Ok(request) = ui.requests.try_recv() {
        match request {
            UiRequest::Call(command) => call(ui, command),
            UiRequest::Subscribe(sink) => ui.subscribers.borrow_mut().push(sink),
            UiRequest::Show => {
                // SAFETY: `ui.window` is a live window of this thread.
                unsafe {
                    let _ = ShowWindow(ui.window, SW_SHOW);
                    let _ = SetForegroundWindow(ui.window);
                }
                fit(ui.window, &ui.controller);
            }
            UiRequest::Hide => {
                // SAFETY: as above.
                unsafe {
                    let _ = ShowWindow(ui.window, SW_HIDE);
                }
            }
            UiRequest::Stop => {
                // SAFETY: ends the message loop of this thread.
                unsafe { PostQuitMessage(0) };
                return;
            }
        }
    }
}

fn call(ui: &Rc<Ui>, command: CdpCommand) {
    if command.session_id.is_some() {
        // Worker sessions are only used by the discovery mode, which runs on Chromium.
        return command.respond(Err(BridgeError::protocol(
            "child sessions are not supported by the WebView2 engine",
        )));
    }
    let method = HSTRING::from(command.method.as_str());
    let parameters = HSTRING::from(command.params.to_string());
    let pending = Rc::new(RefCell::new(Some(command)));
    let answered = pending.clone();
    let handler =
        CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |code, json| {
            if let Some(command) = answered.borrow_mut().take() {
                command.respond(match code {
                    Ok(()) => Ok(serde_json::from_str(&json).unwrap_or(Value::Null)),
                    Err(error) => Err(protocol_failure(&error.to_string(), &json)),
                });
            }
            Ok(())
        }));
    // SAFETY: COM call on the thread that created the WebView.
    if let Err(error) = unsafe {
        ui.webview
            .CallDevToolsProtocolMethod(&method, &parameters, &handler)
    } && let Some(command) = pending.borrow_mut().take()
    {
        command.respond(Err(protocol_failure(&error.to_string(), "")));
    }
}

/// WebView2 reports a failed command as an HRESULT plus, sometimes, the protocol error JSON.
fn protocol_failure(hresult: &str, json: &str) -> BridgeError {
    let message = serde_json::from_str::<Value>(json).ok().and_then(|value| {
        value
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_owned)
    });
    BridgeError::protocol(message.unwrap_or_else(|| hresult.to_owned()))
}

extern "system" fn window_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(ui) = ui() else {
        // SAFETY: default handling of a message for a window of this thread.
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    };
    match message {
        WM_DRAIN => drain(&ui),
        WM_SIZE => fit(window, &ui.controller),
        // Closing the sign-in window only hides it: the page is the backend.
        WM_CLOSE => {
            // SAFETY: `window` is a live window of this thread.
            unsafe {
                let _ = ShowWindow(window, SW_HIDE);
            }
        }
        // SAFETY: as above.
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}
