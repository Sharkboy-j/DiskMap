use objc2::{
    msg_send,
    rc::{Allocated, Retained},
    runtime::AnyObject,
};
use objc2_foundation::{NSBundle, NSString};
use std::cell::OnceCell;

thread_local! {
    static CONTROLLER: OnceCell<Option<Retained<AnyObject>>> = const { OnceCell::new() };
}

fn load() -> Option<Retained<AnyObject>> {
    let bundle = NSBundle::mainBundle();
    let directory = bundle.privateFrameworksPath()?;
    let path = NSString::from_str(&format!("{directory}/Sparkle.framework"));
    let framework = NSBundle::bundleWithPath(&path)?;
    // Контроллер Sparkle создаётся один раз в главном потоке после запуска AppKit.
    unsafe {
        if framework.load() == false {
            return None;
        }
        let class = framework.classNamed(&NSString::from_str("SPUStandardUpdaterController"))?;
        let instance: Allocated<AnyObject> = msg_send![class, alloc];
        let delegate: Option<&AnyObject> = None;
        msg_send![instance, initWithUpdaterDelegate: delegate, userDriverDelegate: delegate]
    }
}

pub fn start() -> bool {
    CONTROLLER.with(|controller| controller.get_or_init(load).is_some())
}

pub fn check() {
    CONTROLLER.with(|controller| {
        if let Some(Some(updater)) = controller.get() {
            let sender: Option<&AnyObject> = None;
            unsafe {
                let _: () = msg_send![updater, checkForUpdates: sender];
            }
        }
    });
}
