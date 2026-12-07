//! Works out whether the element with keyboard focus (in any app) is a text box.
//! `Some(true)` / `Some(false)` when we can tell, `None` when we can't (then the
//! caller pastes anyway rather than waiting forever).

#[cfg(windows)]
pub use windows_impl::Probe;

#[cfg(target_os = "macos")]
pub use mac_impl::{request_access, Probe};

#[cfg(not(any(windows, target_os = "macos")))]
pub struct Probe;

#[cfg(not(any(windows, target_os = "macos")))]
impl Probe {
    pub fn new() -> Self {
        Probe
    }
    pub fn text_focused(&self) -> Option<bool> {
        None
    }
}

#[cfg(windows)]
mod windows_impl {
    use windows::core::Interface;
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Accessibility::*;

    /// UI Automation client. Create and use it on one thread only.
    pub struct Probe {
        automation: Option<IUIAutomation>,
    }

    /// Window classes of editors and terminals that don't report as Edit controls.
    const TEXT_CLASSES: &[&str] = &[
        "TermControl",
        "ConsoleWindowClass",
        "PseudoConsoleWindow",
        "_WwG",
        "Scintilla",
    ];

    impl Probe {
        pub fn new() -> Self {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let automation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();
                Probe { automation }
            }
        }

        fn pattern<T: Interface>(el: &IUIAutomationElement, id: UIA_PATTERN_ID) -> Option<T> {
            unsafe { el.GetCurrentPatternAs::<T>(id).ok() }
        }

        pub fn text_focused(&self) -> Option<bool> {
            let automation = self.automation.as_ref()?;
            unsafe {
                let el = automation.GetFocusedElement().ok()?;
                let control = el.CurrentControlType().ok()?;
                let class = el
                    .CurrentClassName()
                    .map(|b| b.to_string())
                    .unwrap_or_default();

                if TEXT_CLASSES.iter().any(|c| class.eq_ignore_ascii_case(c))
                    || class.to_ascii_lowercase().starts_with("richedit")
                {
                    return Some(true);
                }

                let value_writable = Self::pattern::<IUIAutomationValuePattern>(&el, UIA_ValuePatternId)
                    .and_then(|p| p.CurrentIsReadOnly().ok())
                    .map(|ro| !ro.as_bool());

                if control == UIA_EditControlTypeId {
                    return Some(value_writable != Some(false));
                }
                if value_writable == Some(true)
                    && (control == UIA_DocumentControlTypeId
                        || control == UIA_ComboBoxControlTypeId
                        || control == UIA_GroupControlTypeId
                        || control == UIA_PaneControlTypeId
                        || control == UIA_CustomControlTypeId
                        || control == UIA_TextControlTypeId)
                {
                    return Some(true);
                }
                if control == UIA_DocumentControlTypeId
                    && Self::pattern::<IUIAutomationTextEditPattern>(&el, UIA_TextEditPatternId).is_some()
                    && value_writable != Some(false)
                {
                    return Some(true);
                }
                Some(false)
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod mac_impl {
    use core_foundation::base::{CFGetTypeID, CFRelease, CFTypeRef, TCFType};
    use core_foundation::string::{CFString, CFStringGetTypeID, CFStringRef};

    type AXUIElementRef = CFTypeRef;
    const AX_ERROR_NO_VALUE: i32 = -25212;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrusted() -> u8;
        fn AXIsProcessTrustedWithOptions(options: CFTypeRef) -> u8;
        fn AXUIElementCreateSystemWide() -> AXUIElementRef;
        fn AXUIElementCopyAttributeValue(
            element: AXUIElementRef,
            attribute: CFStringRef,
            value: *mut CFTypeRef,
        ) -> i32;
        fn AXUIElementIsAttributeSettable(
            element: AXUIElementRef,
            attribute: CFStringRef,
            settable: *mut u8,
        ) -> i32;
    }

    /// Asks macOS for the Accessibility permission (shows the system prompt once)
    /// if the app doesn't have it yet. The shortcut, pasting and text box detection
    /// all need it.
    pub fn request_access() {
        use core_foundation::boolean::CFBoolean;
        use core_foundation::dictionary::CFDictionary;
        let options = CFDictionary::from_CFType_pairs(&[(
            CFString::from_static_string("AXTrustedCheckOptionPrompt"),
            CFBoolean::true_value(),
        )]);
        unsafe {
            AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef() as CFTypeRef);
        }
    }

    pub struct Probe;

    impl Probe {
        pub fn new() -> Self {
            Probe
        }

        pub fn text_focused(&self) -> Option<bool> {
            unsafe {
                if AXIsProcessTrusted() == 0 {
                    return None;
                }
                let system = AXUIElementCreateSystemWide();
                if system.is_null() {
                    return None;
                }
                let mut focused: CFTypeRef = std::ptr::null();
                let attr = CFString::from_static_string("AXFocusedUIElement");
                let err = AXUIElementCopyAttributeValue(system, attr.as_concrete_TypeRef(), &mut focused);
                CFRelease(system);
                if err == AX_ERROR_NO_VALUE {
                    return Some(false);
                }
                if err != 0 || focused.is_null() {
                    return None;
                }

                let mut result = None;
                let mut role: CFTypeRef = std::ptr::null();
                let role_attr = CFString::from_static_string("AXRole");
                if AXUIElementCopyAttributeValue(focused, role_attr.as_concrete_TypeRef(), &mut role) == 0
                    && !role.is_null()
                {
                    if CFGetTypeID(role) == CFStringGetTypeID() {
                        let role = CFString::wrap_under_create_rule(role as CFStringRef).to_string();
                        result = Some(matches!(
                            role.as_str(),
                            "AXTextField" | "AXTextArea" | "AXComboBox" | "AXSearchField"
                        ));
                    } else {
                        CFRelease(role);
                    }
                }
                if result != Some(true) {
                    let mut settable = 0u8;
                    let value_attr = CFString::from_static_string("AXValue");
                    if AXUIElementIsAttributeSettable(focused, value_attr.as_concrete_TypeRef(), &mut settable) == 0
                        && settable != 0
                    {
                        result = Some(true);
                    }
                }
                CFRelease(focused);
                result
            }
        }
    }
}
