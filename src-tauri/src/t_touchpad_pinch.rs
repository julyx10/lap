//! Touchpad pinch on Linux.
//!
//! WebKitGTK handles a touchpad pinch itself: it magnifies the whole page and
//! sends the page no event it could cancel, so a pinch over an open photo
//! zoomed the entire UI instead of the photo. WebView2 reports the same
//! gesture to the page as a series of ctrl+wheel events, which Image.vue and
//! Video.vue already turn into a zoom of the photo or video.
//!
//! This makes Linux behave the same way: the pinch events are taken away from
//! WebKit before it sees them, and each step is handed to the page as the
//! ctrl+wheel event Chromium would have sent for it.

use std::cell::Cell;

use gtk::gdk;
use gtk::glib::Propagation;
use gtk::prelude::*;
use tauri::Runtime;
use tauri::plugin::{Builder, TauriPlugin};

/// Chromium's convention for a touchpad pinch: deltaY = -ln(step ratio) * 96.
/// The frontend inverts it with exp(-deltaY / 96).
const WHEEL_UNITS: f64 = 96.0;

/// The frontend treats a ctrl+wheel event as a pinch only while |deltaY| < 50;
/// anything larger is read as a mouse-wheel notch.
const MAX_STEP: f64 = 48.0;

/// The wheel deltaY that moves the page from the pinch scale it has already
/// been told about (`applied`) towards the gesture's current scale. Both are
/// cumulative since the gesture began, as GDK reports them.
fn wheel_delta(applied: f64, current: f64) -> Option<f64> {
    if !applied.is_finite() || !current.is_finite() || applied <= 0.0 || current <= 0.0 {
        return None;
    }
    let delta = (-(current / applied).ln() * WHEEL_UNITS).clamp(-MAX_STEP, MAX_STEP);
    (delta.abs() > 1e-9).then_some(delta)
}

/// The scale the page has been told about once it has handled `delta`.
fn scale_after(applied: f64, delta: f64) -> f64 {
    applied * (-delta / WHEEL_UNITS).exp()
}

fn wheel_script(x: f64, y: f64, delta_y: f64) -> String {
    format!(
        "(function(x,y,d){{var t=document.elementFromPoint(x,y)||document.documentElement;\
         t.dispatchEvent(new WheelEvent('wheel',{{deltaY:d,deltaMode:0,ctrlKey:true,\
         clientX:x,clientY:y,bubbles:true,cancelable:true,view:window}}));}})({x},{y},{delta_y})"
    )
}

pub fn plugin<R: Runtime>() -> TauriPlugin<R> {
    Builder::<R, ()>::new("touchpad-pinch")
        .on_webview_ready(|webview| {
            let page = webview.clone();
            let attached = webview.with_webview(move |platform| {
                // Cumulative gesture scale the page has been told about so far.
                let applied = Cell::new(1.0_f64);
                platform.inner().connect_event(move |_view, event| {
                    let Some(pinch) = event.downcast_ref::<gdk::EventTouchpadPinch>() else {
                        return Propagation::Proceed;
                    };
                    let raw: &gdk::ffi::GdkEventTouchpadPinch = pinch.as_ref();
                    match i32::from(raw.phase) {
                        gdk::ffi::GDK_TOUCHPAD_GESTURE_PHASE_BEGIN => applied.set(1.0),
                        // END and CANCEL carry no usable scale (the Wayland
                        // backend reports 1), so only UPDATE moves the zoom.
                        gdk::ffi::GDK_TOUCHPAD_GESTURE_PHASE_UPDATE if pinch.n_fingers() == 2 => {
                            if let Some(delta) = wheel_delta(applied.get(), pinch.scale()) {
                                let (x, y) = pinch.position();
                                if x.is_finite() && y.is_finite() {
                                    applied.set(scale_after(applied.get(), delta));
                                    let _ = page.eval(wheel_script(x, y, delta));
                                }
                            }
                        }
                        _ => {
                            if crate::t_log::is_verbose() {
                                crate::t_log::debug(
                                    "pinch",
                                    &format!(
                                        "touchpad pinch on '{}' ended at {:.2}x",
                                        page.label(),
                                        applied.get()
                                    ),
                                );
                            }
                        }
                    }
                    // Never let WebKit see a touchpad pinch: it would zoom the page.
                    Propagation::Stop
                });
            });
            if let Err(error) = attached {
                crate::t_log::warn(
                    "pinch",
                    &format!("Could not attach the touchpad pinch handler: {error}"),
                );
            }
        })
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_multiply_back_to_the_gesture_scale() {
        // Replays a pinch the way the frontend applies it.
        let mut applied = 1.0;
        let mut zoom = 1.0;
        for scale in [1.02, 1.1, 1.35, 1.8, 2.0, 1.6, 0.7] {
            // One step per GDK update is the norm; a jump may need a few.
            for _ in 0..8 {
                let Some(delta) = wheel_delta(applied, scale) else {
                    break;
                };
                assert!(delta.abs() < 50.0);
                applied = scale_after(applied, delta);
                zoom *= (-delta / 96.0_f64).exp();
            }
            assert!(
                (zoom - scale).abs() < 1e-6,
                "zoom {zoom} should match {scale}"
            );
        }
    }

    #[test]
    fn spreading_fingers_gives_a_negative_delta() {
        assert!(wheel_delta(1.0, 1.2).unwrap() < 0.0);
        assert!(wheel_delta(1.2, 1.0).unwrap() > 0.0);
    }

    #[test]
    fn no_event_without_a_usable_change() {
        assert_eq!(wheel_delta(1.5, 1.5), None);
        assert_eq!(wheel_delta(1.0, 0.0), None);
        assert_eq!(wheel_delta(1.0, f64::NAN), None);
        assert_eq!(wheel_delta(0.0, 1.0), None);
    }

    #[test]
    fn a_large_jump_is_split_into_pinch_sized_steps() {
        let delta = wheel_delta(1.0, 4.0).unwrap();
        assert_eq!(delta, -MAX_STEP);
        assert!(scale_after(1.0, delta) < 4.0);
    }

    #[test]
    fn script_carries_the_position_and_delta() {
        let script = wheel_script(600.0, 400.5, -17.25);
        assert!(script.ends_with("(600,400.5,-17.25)"));
        assert!(script.contains("ctrlKey:true"));
    }
}
