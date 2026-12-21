use smithay::backend::input::{
    AbsolutePositionEvent, Device, DeviceCapability, Event, GestureBeginEvent, GestureEndEvent,
    GesturePinchBeginEvent, GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent,
    GestureSwipeEndEvent, GestureSwipeUpdateEvent, InputBackend, InputTime, KeyState,
    KeyboardKeyEvent, Keycode, TouchCancelEvent, TouchDownEvent, TouchEvent, TouchFrameEvent,
    TouchMotionEvent, TouchSlot, TouchUpEvent, UnusedEvent,
};
use smithay::output::Output;

use crate::input::backend_ext::NiriInputDevice;

pub struct TestInputBackend;

#[derive(PartialEq, Eq, Hash)]
pub struct TestInputDevice;

pub struct TestKeyboardKeyEvent {
    pub time: InputTime,
    pub code: Keycode,
    pub state: KeyState,
    pub count: u32,
}

/// ashd: a touchscreen event (down, motion, up, frame or cancel, by the `InputEvent` variant it
/// is sent in). The position is already in the output's logical coordinates (`x_transformed`
/// ignores the size): the replay tests do the device-unit conversion themselves.
pub struct TestTouchEvent {
    pub time: InputTime,
    pub slot: TouchSlot,
    pub x: f64,
    pub y: f64,
}

/// ashd: a touchpad swipe or pinch event (begin, update or end, by the `InputEvent` variant).
/// Deltas are libinput's (not inverted: the test device has no natural scrolling).
#[derive(Clone, Copy)]
pub struct TestGestureEvent {
    pub time: InputTime,
    pub fingers: u32,
    pub dx: f64,
    pub dy: f64,
    pub scale: f64,
    pub cancelled: bool,
}

impl InputBackend for TestInputBackend {
    type Device = TestInputDevice;

    type KeyboardKeyEvent = TestKeyboardKeyEvent;
    type PointerAxisEvent = UnusedEvent;
    type PointerButtonEvent = UnusedEvent;
    type PointerMotionEvent = UnusedEvent;
    type PointerMotionAbsoluteEvent = UnusedEvent;

    type GestureSwipeBeginEvent = TestGestureEvent;
    type GestureSwipeUpdateEvent = TestGestureEvent;
    type GestureSwipeEndEvent = TestGestureEvent;
    type GesturePinchBeginEvent = TestGestureEvent;
    type GesturePinchUpdateEvent = TestGestureEvent;
    type GesturePinchEndEvent = TestGestureEvent;
    type GestureHoldBeginEvent = UnusedEvent;
    type GestureHoldEndEvent = UnusedEvent;

    type TouchDownEvent = TestTouchEvent;
    type TouchUpEvent = TestTouchEvent;
    type TouchMotionEvent = TestTouchEvent;
    type TouchCancelEvent = TestTouchEvent;
    type TouchFrameEvent = TestTouchEvent;
    type TabletToolAxisEvent = UnusedEvent;
    type TabletToolProximityEvent = UnusedEvent;
    type TabletToolTipEvent = UnusedEvent;
    type TabletToolButtonEvent = UnusedEvent;

    type SwitchToggleEvent = UnusedEvent;

    type SpecialEvent = UnusedEvent;
}

impl Device for TestInputDevice {
    fn id(&self) -> String {
        String::from("test")
    }

    fn name(&self) -> String {
        String::from("test input device")
    }

    fn has_capability(&self, capability: DeviceCapability) -> bool {
        matches!(capability, DeviceCapability::Keyboard)
    }

    fn usb_id(&self) -> Option<(u32, u32)> {
        None
    }

    fn syspath(&self) -> Option<std::path::PathBuf> {
        None
    }
}

impl NiriInputDevice for TestInputDevice {
    fn output(&self, _state: &crate::niri::State) -> Option<Output> {
        None
    }
}

impl Event<TestInputBackend> for TestKeyboardKeyEvent {
    fn time(&self) -> InputTime {
        self.time
    }

    fn device(&self) -> <TestInputBackend as InputBackend>::Device {
        TestInputDevice
    }
}

impl KeyboardKeyEvent<TestInputBackend> for TestKeyboardKeyEvent {
    fn key_code(&self) -> Keycode {
        self.code
    }

    fn state(&self) -> KeyState {
        self.state
    }

    fn count(&self) -> u32 {
        self.count
    }
}

impl Event<TestInputBackend> for TestTouchEvent {
    fn time(&self) -> InputTime {
        self.time
    }

    fn device(&self) -> <TestInputBackend as InputBackend>::Device {
        TestInputDevice
    }
}

impl TouchEvent<TestInputBackend> for TestTouchEvent {
    fn slot(&self) -> TouchSlot {
        self.slot
    }
}

impl AbsolutePositionEvent<TestInputBackend> for TestTouchEvent {
    fn x(&self) -> f64 {
        self.x
    }

    fn y(&self) -> f64 {
        self.y
    }

    fn x_transformed(&self, _width: i32) -> f64 {
        self.x
    }

    fn y_transformed(&self, _height: i32) -> f64 {
        self.y
    }
}

impl TouchDownEvent<TestInputBackend> for TestTouchEvent {}
impl TouchMotionEvent<TestInputBackend> for TestTouchEvent {}
impl TouchUpEvent<TestInputBackend> for TestTouchEvent {}
impl TouchCancelEvent<TestInputBackend> for TestTouchEvent {}
impl TouchFrameEvent<TestInputBackend> for TestTouchEvent {}

impl Event<TestInputBackend> for TestGestureEvent {
    fn time(&self) -> InputTime {
        self.time
    }

    fn device(&self) -> <TestInputBackend as InputBackend>::Device {
        TestInputDevice
    }
}

impl GestureBeginEvent<TestInputBackend> for TestGestureEvent {
    fn fingers(&self) -> u32 {
        self.fingers
    }
}

impl GestureEndEvent<TestInputBackend> for TestGestureEvent {
    fn cancelled(&self) -> bool {
        self.cancelled
    }
}

impl GestureSwipeUpdateEvent<TestInputBackend> for TestGestureEvent {
    fn delta_x(&self) -> f64 {
        self.dx
    }

    fn delta_y(&self) -> f64 {
        self.dy
    }
}

impl GesturePinchUpdateEvent<TestInputBackend> for TestGestureEvent {
    fn delta_x(&self) -> f64 {
        self.dx
    }

    fn delta_y(&self) -> f64 {
        self.dy
    }

    fn scale(&self) -> f64 {
        self.scale
    }

    fn rotation(&self) -> f64 {
        0.
    }
}

impl GestureSwipeBeginEvent<TestInputBackend> for TestGestureEvent {}
impl GestureSwipeEndEvent<TestInputBackend> for TestGestureEvent {}
impl GesturePinchBeginEvent<TestInputBackend> for TestGestureEvent {}
impl GesturePinchEndEvent<TestInputBackend> for TestGestureEvent {}
