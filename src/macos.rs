// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors

use anyhow::{Context, Result, ensure};
use async_channel::{Receiver, Sender};
use gpui_kit::{App, Global};
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSApplication, NSApplicationTerminateReply, NSMenuItem};
use objc2_foundation::{NSBundle, NSObject, NSString};
use std::cell::{Cell, OnceCell};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::rc::Rc;

pub mod update;

pub fn use_bundle_executable() -> Result<()> {
    let executable = std::env::current_exe()?;
    let real_path = executable.canonicalize()?;
    if real_path != executable
        && let Some(bin_dir) = real_path.parent()
        && bin_dir.ends_with("Contents/MacOS")
        && bin_dir.join("../Info.plist").is_file()
    {
        // A symlink such as /usr/local/bin/ditka otherwise makes Cocoa treat
        // the process as unbundled, so Sparkle cannot find the host app.
        let error = Command::new(&real_path)
            .args(std::env::args_os().skip(1))
            .exec();
        return Err(error).with_context(|| format!("cannot launch {}", real_path.display()));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum QuitPhase {
    Idle,
    Ready,
    Revoked,
    Pending,
    ReplyScheduled,
}

thread_local! {
    static QUIT_REQUESTS: OnceCell<Sender<()>> = const { OnceCell::new() };
    static QUIT_PHASE: Cell<QuitPhase> = const { Cell::new(QuitPhase::Idle) };
}

pub fn install_quit_handler() -> Result<Receiver<()>> {
    let (sender, receiver) = async_channel::bounded(1);
    let delegate = AnyClass::get(c"GPUIApplicationDelegate")
        .context("GPUI's macOS application delegate is missing")?;
    // Install the hook before GPUI attaches its delegate to NSApplication.
    // AppKit may cache which selectors the delegate implements when setting it.
    let added = unsafe {
        let implementation = std::mem::transmute::<
            extern "C-unwind" fn(&AnyObject, Sel, &NSApplication) -> NSApplicationTerminateReply,
            Imp,
        >(should_terminate);
        objc2::ffi::class_addMethod(
            std::ptr::from_ref(delegate).cast_mut(),
            sel!(applicationShouldTerminate:),
            implementation,
            c"Q@:@".as_ptr(),
        )
    };
    ensure!(
        added.as_bool(),
        "cannot register Ditka's macOS quit handler"
    );
    QUIT_REQUESTS.with(|requests| {
        assert!(requests.set(sender).is_ok());
    });
    Ok(receiver)
}

pub fn document_opened() {
    // GPUI schedules terminate: asynchronously. A file can open in between.
    if QUIT_PHASE.get() == QuitPhase::Ready {
        QUIT_PHASE.set(QuitPhase::Revoked);
    }
}

pub fn quit_after_close(cx: &App) {
    if !reply_to_quit(cx, true) {
        QUIT_PHASE.set(QuitPhase::Ready);
        cx.quit();
    }
}

extern "C-unwind" fn should_terminate(
    _: &AnyObject,
    _: Sel,
    _: &NSApplication,
) -> NSApplicationTerminateReply {
    termination_reply()
}

fn termination_reply() -> NSApplicationTerminateReply {
    match QUIT_PHASE.get() {
        // GPUI calls terminate: on the main dispatch queue. Returning Later
        // here would wait for a reply queued behind that very call.
        QuitPhase::Ready => return NSApplicationTerminateReply::TerminateNow,
        QuitPhase::Revoked => {
            QUIT_PHASE.set(QuitPhase::Idle);
            return NSApplicationTerminateReply::TerminateCancel;
        }
        QuitPhase::Pending | QuitPhase::ReplyScheduled => {
            return NSApplicationTerminateReply::TerminateLater;
        }
        QuitPhase::Idle => {}
    }
    let queued = QUIT_REQUESTS.with(|requests| {
        requests
            .get()
            .is_some_and(|sender| sender.try_send(()).is_ok())
    });
    if queued {
        QUIT_PHASE.set(QuitPhase::Pending);
        NSApplicationTerminateReply::TerminateLater
    } else {
        NSApplicationTerminateReply::TerminateCancel
    }
}

pub fn reply_to_quit(cx: &App, allow: bool) -> bool {
    match QUIT_PHASE.get() {
        QuitPhase::Idle | QuitPhase::Ready | QuitPhase::Revoked => return false,
        QuitPhase::ReplyScheduled => return true,
        QuitPhase::Pending => QUIT_PHASE.set(QuitPhase::ReplyScheduled),
    }
    // Terminates synchronously on success, so reply outside GPUI's app update.
    cx.foreground_executor()
        .spawn(async move {
            QUIT_PHASE.set(QuitPhase::Idle);
            let main = MainThreadMarker::new().expect("quit reply must run on the main thread");
            NSApplication::sharedApplication(main).replyToApplicationShouldTerminate(allow);
        })
        .detach();
    true
}

struct UpdaterMenu {
    _delegate: Retained<update::UpdateDelegate>,
    _controller: Retained<AnyObject>,
    _preferences: Retained<UpdatePreferences>,
}
impl Global for UpdaterMenu {}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Retained<AnyObject>]
    struct UpdatePreferences;

    impl UpdatePreferences {
        #[unsafe(method(toggleAutomaticChecks:))]
        fn toggle_automatic_checks(&self, item: &NSMenuItem) {
            let enabled = !self.automatically_checks();
            // SPUUpdater persists this setting in the host's UserDefaults.
            unsafe {
                let _: () = msg_send![self.ivars(), setAutomaticallyChecksForUpdates: Bool::new(enabled)];
            }
            item.setState(isize::from(enabled));
        }

        #[unsafe(method(validateMenuItem:))]
        fn validate_menu_item(&self, item: &NSMenuItem) -> Bool {
            item.setState(isize::from(self.automatically_checks()));
            Bool::YES
        }
    }
);

impl UpdatePreferences {
    fn automatically_checks(&self) -> bool {
        let enabled: Bool = unsafe { msg_send![self.ivars(), automaticallyChecksForUpdates] };
        enabled.as_bool()
    }
}

pub fn start_updater(cx: &mut App, usage: Option<Rc<update::BundleUse>>) {
    let Some(usage) = usage else { return };
    let bundle = NSBundle::mainBundle();
    if bundle
        .objectForInfoDictionaryKey(&NSString::from_str("SUFeedURL"))
        .is_none()
    {
        return;
    }
    match UpdaterMenu::install(&bundle, usage) {
        Ok(updater) => cx.set_global(updater),
        Err(error) => eprintln!("ditka: cannot start Sparkle: {error:#}"),
    }
}

impl UpdaterMenu {
    fn install(bundle: &NSBundle, usage: Rc<update::BundleUse>) -> Result<Self> {
        let main = MainThreadMarker::new().expect("Sparkle must start on the main thread");
        let menu = NSApplication::sharedApplication(main)
            .mainMenu()
            .and_then(|menu| menu.itemAtIndex(0))
            .and_then(|item| item.submenu())
            .context("Ditka's application menu is missing")?;

        // Load only from the signed app bundle. Unbundled Cargo/CLI runs have no
        // dependency on Sparkle at process launch.
        let url = bundle
            .privateFrameworksURL()
            .context("Ditka's Frameworks folder is missing")?
            .URLByAppendingPathComponent(&NSString::from_str("Sparkle.framework"))
            .context("cannot locate Sparkle.framework")?;
        let sparkle = NSBundle::bundleWithURL(&url).context("Sparkle.framework is missing")?;
        unsafe { sparkle.loadAndReturnError() }.map_err(|error| anyhow::anyhow!("{error}"))?;

        let delegate = update::UpdateDelegate::new(main, usage);
        let controller_class = AnyClass::get(c"SPUStandardUpdaterController")
            .context("Sparkle did not register its updater controller")?;
        let controller: Retained<AnyObject> = unsafe {
            let allocated: Allocated<AnyObject> = msg_send![controller_class, alloc];
            msg_send![
                allocated,
                initWithStartingUpdater: Bool::YES,
                updaterDelegate: &*delegate,
                userDriverDelegate: None::<&AnyObject>
            ]
        };
        let updater: Retained<AnyObject> = unsafe { msg_send![&controller, updater] };
        let preferences: Retained<UpdatePreferences> = unsafe {
            msg_send![
                super(UpdatePreferences::alloc(main).set_ivars(updater)),
                init
            ]
        };
        let check = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(main),
                &NSString::from_str("Check for Updates…"),
                Some(sel!(checkForUpdates:)),
                &NSString::from_str(""),
            )
        };
        let automatic = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(main),
                &NSString::from_str("Automatically Check for Updates"),
                Some(sel!(toggleAutomaticChecks:)),
                &NSString::from_str(""),
            )
        };
        unsafe {
            check.setTarget(Some(&controller));
            automatic.setTarget(Some(preferences.as_ref()));
        }
        menu.insertItem_atIndex(&check, 0);
        menu.insertItem_atIndex(&automatic, 1);
        menu.insertItem_atIndex(&NSMenuItem::separatorItem(main), 2);
        Ok(Self {
            _controller: controller,
            _delegate: delegate,
            _preferences: preferences,
        })
    }
}

#[derive(Debug)]
pub enum InstallError {
    Cancelled,
    Authorization,
    File(std::io::Error),
}

pub const CLI_SOURCE: &str = "/Applications/Ditka.app/Contents/MacOS/ditka";

pub fn install_cli() -> Result<(), InstallError> {
    install_link(Path::new("/usr/local/bin"), authorize_install)
}

fn install_link(
    bin: &Path,
    authorize: impl FnOnce() -> Result<(), InstallError>,
) -> Result<(), InstallError> {
    use std::{fs, io::ErrorKind, os::unix::fs::symlink};

    let source = Path::new(CLI_SOURCE);
    let link = bin.join("ditka");
    let installed = || fs::read_link(&link).is_ok_and(|target| target == source);
    let result = fs::create_dir_all(bin).and_then(|()| symlink(source, &link));
    let Err(error) = result else { return Ok(()) };
    if installed() {
        return Ok(());
    }
    if error.kind() != ErrorKind::PermissionDenied
        || !fs::symlink_metadata(&link).is_err_and(|e| e.kind() == ErrorKind::NotFound)
    {
        return Err(InstallError::File(error));
    }

    authorize()?;
    if installed() {
        Ok(())
    } else {
        Err(InstallError::Authorization)
    }
}

fn authorize_install() -> Result<(), InstallError> {
    // Only the fixed mkdir and non-replacing ln commands run as administrator.
    let output = Command::new("/usr/bin/osascript")
        .args(["-e", include_str!("../macos/install-cli.applescript")])
        .output()
        .map_err(|_| InstallError::Authorization)?;
    if output.status.success() && output.stdout == b"cancelled\n" {
        return Err(InstallError::Cancelled);
    }
    if output.status.success() {
        Ok(())
    } else {
        Err(InstallError::Authorization)
    }
}

#[cfg(test)]
mod install_tests {
    use super::*;
    use std::fs;

    #[test]
    fn installs_once_and_preserves_conflicts_without_authorization() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let link = bin.join("ditka");
        let install = || install_link(&bin, || panic!("unexpected authorization"));
        install().unwrap();
        install().unwrap();
        assert_eq!(fs::read_link(&link).unwrap(), Path::new(CLI_SOURCE));
        fs::remove_file(&link).unwrap();
        fs::write(&link, "existing").unwrap();
        assert!(matches!(install(), Err(InstallError::File(_))));
        assert_eq!(fs::read_to_string(link).unwrap(), "existing");
    }

    #[test]
    fn protected_directory_allows_cancel_and_requires_verified_link() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path();
        let permissions = fs::metadata(bin).unwrap().permissions();
        fs::set_permissions(bin, fs::Permissions::from_mode(0o555)).unwrap();
        assert!(matches!(
            install_link(bin, || Err(InstallError::Cancelled)),
            Err(InstallError::Cancelled)
        ));
        assert!(matches!(
            install_link(bin, || Ok(())),
            Err(InstallError::Authorization)
        ));
        install_link(bin, || {
            fs::set_permissions(bin, permissions).unwrap();
            symlink(CLI_SOURCE, bin.join("ditka")).unwrap();
            Ok(())
        })
        .unwrap();
    }
}

#[cfg(test)]
mod quit_tests {
    use super::*;

    #[test]
    fn approved_quit_is_synchronous_until_another_document_opens() {
        QUIT_PHASE.set(QuitPhase::Ready);
        assert_eq!(
            termination_reply(),
            NSApplicationTerminateReply::TerminateNow
        );
        document_opened();
        assert!(QUIT_PHASE.get() == QuitPhase::Revoked);
        assert_eq!(
            termination_reply(),
            NSApplicationTerminateReply::TerminateCancel
        );
        assert!(QUIT_PHASE.get() == QuitPhase::Idle);
    }
}
