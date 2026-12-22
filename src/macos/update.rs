// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors

use anyhow::{Context, Result};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool},
};
use objc2_foundation::{NSDictionary, NSError, NSLocalizedDescriptionKey, NSObject, NSString};
use std::{cell::Cell, fs::File, path::Path, rc::Rc};

// All processes using the same bundle share a read-only lock, including CLI
// launches. The second lock serializes conversions: flock can drop a shared
// lock before discovering that another reader prevents an exclusive lock.
pub struct BundleUse {
    users: File,
    conversion: File,
    exclusive: Cell<bool>,
}

impl BundleUse {
    fn open(executable: &Path) -> Result<Self> {
        let users = File::open(executable)?;
        let conversion = File::open(
            executable
                .parent()
                .context("missing executable directory")?
                .join("../Info.plist"),
        )?;
        users.try_lock_shared().context("Ditka is checking for or installing an update. Finish or dismiss the update in the running app and try again.")?;
        Ok(Self {
            users,
            conversion,
            exclusive: Cell::new(false),
        })
    }

    fn reserve(&self) -> bool {
        if self.exclusive.get() {
            return true;
        }
        if self.conversion.try_lock().is_err() {
            return false;
        }
        if self.users.try_lock().is_err() {
            self.users.lock_shared().expect("restore Ditka bundle lock");
            self.conversion.unlock().expect("release conversion lock");
            return false;
        }
        self.exclusive.set(true);
        true
    }

    fn release(&self) {
        if self.exclusive.replace(false) {
            self.users.lock_shared().expect("restore Ditka bundle lock");
            self.conversion.unlock().expect("release conversion lock");
        }
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Rc<BundleUse>]
    pub(super) struct UpdateDelegate;

    impl UpdateDelegate {
        // Check before Sparkle can stage an install, including resumed updates.
        // A relaunch veto alone is too late for an install scheduled on quit.
        #[unsafe(method(updater:mayPerformUpdateCheck:error:))]
        fn may_check(&self, _updater: &AnyObject, _check: isize, error: *mut *mut NSError) -> Bool {
            if self.ivars().reserve() {
                return Bool::YES;
            }
            if !error.is_null() {
                let message = NSString::from_str("Quit other copies of Ditka, including those opened from Terminal, then check for updates again.");
                unsafe {
                    let info = NSDictionary::<NSString, AnyObject>::from_slices(&[NSLocalizedDescriptionKey], &[&message]);
                    let reason = NSError::errorWithDomain_code_userInfo(&NSString::from_str("xyz.novelt.ditka"), 1, Some(&info));
                    *error = Retained::autorelease_ptr(reason);
                }
            }
            Bool::NO
        }

        #[unsafe(method(updater:didFinishUpdateCycleForUpdateCheck:error:))]
        fn finished(&self, _updater: &AnyObject, _check: isize, _error: *mut NSError) {
            self.ivars().release();
        }
    }
);

impl UpdateDelegate {
    pub(super) fn new(main: MainThreadMarker, usage: Rc<BundleUse>) -> Retained<Self> {
        unsafe { msg_send![super(Self::alloc(main).set_ivars(usage)), init] }
    }
}

pub fn register() -> Result<Option<Rc<BundleUse>>> {
    let executable = std::env::current_exe()?;
    if !executable.ends_with("Contents/MacOS/ditka") {
        return Ok(None);
    }
    Ok(Some(Rc::new(BundleUse::open(&executable)?)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn cli_and_gui_share_the_update_guard() {
        let tmp = tempfile::tempdir().unwrap();
        let executable = tmp.path().join("Contents/MacOS/ditka");
        fs::create_dir_all(executable.parent().unwrap()).unwrap();
        fs::write(&executable, "").unwrap();
        fs::write(tmp.path().join("Contents/Info.plist"), "").unwrap();
        let link = tmp.path().join("ditka");
        symlink(&executable, &link).unwrap();
        let gui = BundleUse::open(&executable).unwrap();
        let cli = BundleUse::open(&link.canonicalize().unwrap()).unwrap();
        assert!(!gui.reserve());
        assert!(!cli.reserve());
        drop(cli);
        assert!(gui.reserve());
        assert!(BundleUse::open(&executable).is_err());
        gui.release();
        let other = BundleUse::open(&executable).unwrap();
        assert!(!other.reserve());
        drop(gui);
        assert!(other.reserve());
        drop(other);
        assert!(BundleUse::open(&executable).is_ok());
    }
}
