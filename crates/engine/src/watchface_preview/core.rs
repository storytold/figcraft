//! Brand-neutral analog/digital/mixed watch-face preview model. No actual device/export compatibility claim.
//! All type/coordinate semantics are explicit; rendering and packaging are outside this module.

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum HandRole {
    Hour,
    Minute,
    Second,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DigitalFormat {
    HourMinute,
    HourMinuteSecond,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    Hand(HandRole),
    Digital(DigitalFormat),
    Battery,
    Steps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleClass {
    Hand(HandRole),
    DigitalClock,
    Battery,
    Steps,
}

impl Role {
    fn class(self) -> RoleClass {
        match self {
            Self::Hand(hand) => RoleClass::Hand(hand),
            Self::Digital(_) => RoleClass::DigitalClock,
            Self::Battery => RoleClass::Battery,
            Self::Steps => RoleClass::Steps,
        }
    }
    fn uses_seconds(self) -> bool {
        matches!(self, Self::Hand(HandRole::Second) | Self::Digital(DigitalFormat::HourMinuteSecond))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceMode {
    Analog,
    Digital,
    Hybrid,
}

impl FaceMode {
    fn allows(self, role: Role) -> bool {
        match self {
            Self::Analog => !matches!(role, Role::Digital(_)),
            Self::Digital => !matches!(role, Role::Hand(_)),
            Self::Hybrid => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PointMilli {
    /// Signed coordinates in thousandths of a design unit.
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LayerId(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidLayerId;

impl LayerId {
    pub const fn from_u64(value: u64) -> Self {
        Self(value)
    }

    /// Wider signed input: reject negative and overflowing IDs instead of aliasing silently.
    pub fn checked(value: i128) -> Result<Self, InvalidLayerId> {
        u64::try_from(value).map(Self).map_err(|_| InvalidLayerId)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

pub const MAX_CANDIDATES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    pub layer_id: LayerId,
    /// Explicit semantic tag from a caller, never inferred from a layer name.
    pub role: Option<Role>,
    /// In the hand layer's own coordinates, before rotation.
    pub pivot: PointMilli,
    /// In face coordinates: place the rotated local pivot exactly here.
    pub anchor: PointMilli,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    /// Preview features selected by caller, not a device compatibility database.
    pub seconds: bool,
    pub aod: bool,
    pub battery: bool,
    pub steps: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindError {
    TooManyCandidates { count: usize, max: usize },
    DuplicateLayer(LayerId),
    DuplicateRole(RoleClass),
    MissingRole(RoleClass),
    UnsupportedRole(Role),
    RoleIncompatible { mode: FaceMode, role: Role },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    pub layer_id: LayerId,
    pub role: Role,
    pub pivot: PointMilli,
    pub anchor: PointMilli,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeError {
    Hour,
    Minute,
    Second,
    Millisecond,
}

/// Local civil time supplied by caller. No timezone, system clock, or leap-second inference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Time {
    hour: u8,
    minute: u8,
    second: u8,
    millisecond: u16,
}

impl Time {
    /// Wider signed input is validated before conversion; no wrapping or negative civil time.
    pub fn new(hour: i64, minute: i64, second: i64, millisecond: i64) -> Result<Self, TimeError> {
        let hour = u8::try_from(hour).ok().filter(|v| *v < 24).ok_or(TimeError::Hour)?;
        let minute = u8::try_from(minute).ok().filter(|v| *v < 60).ok_or(TimeError::Minute)?;
        let second = u8::try_from(second).ok().filter(|v| *v < 60).ok_or(TimeError::Second)?;
        let millisecond = u16::try_from(millisecond).ok().filter(|v| *v < 1000).ok_or(TimeError::Millisecond)?;
        Ok(Self { hour, minute, second, millisecond })
    }

    fn at_minute(self) -> Self {
        Self { second: 0, millisecond: 0, ..self }
    }

    fn rotation(self, role: HandRole) -> u32 {
        // Integrate finer components for smooth active preview; integer flooring is specified.
        // At most (43,200,000-1)*360,000,000, well within u64.
        let second_ms = u64::from(self.second) * 1000 + u64::from(self.millisecond);
        let minute_ms = u64::from(self.minute) * 60_000 + second_ms;
        let hour_ms = u64::from(self.hour % 12) * 3_600_000 + minute_ms;
        let (elapsed, period) = match role {
            HandRole::Hour => (hour_ms, 43_200_000),
            HandRole::Minute => (minute_ms, 3_600_000),
            HandRole::Second => (second_ms, 60_000),
        };
        (elapsed * 360_000_000 / period) as u32
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Active,
    Aod,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameError {
    AodUnsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pose {
    pub layer_id: LayerId,
    pub role: HandRole,
    pub pivot: PointMilli,
    pub anchor: PointMilli,
    /// Clockwise microdegrees from a source hand drawn pointing up; always < 360,000,000.
    /// Hidden poses have angle zero and must not be drawn.
    pub angle_microdeg: u32,
    pub visible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DigitalPose {
    pub layer_id: LayerId,
    pub pivot: PointMilli,
    pub anchor: PointMilli,
    pub hour: u8,
    pub minute: u8,
    /// Present only for active HourMinuteSecond preview.
    pub second: Option<u8>,
}

impl DigitalPose {
    /// Neutral 24-hour preview text; locale-specific formatting belongs to the renderer.
    pub fn text(&self) -> String {
        match self.second {
            Some(second) => format!("{:02}:{:02}:{second:02}", self.hour, self.minute),
            None => format!("{:02}:{:02}", self.hour, self.minute),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataError {
    BatteryPercent,
    Steps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreviewData {
    time: Time,
    battery_percent: Option<u8>,
    steps: Option<u64>,
}

impl PreviewData {
    /// None means unavailable; never fabricated zero. No live sensors or private data.
    pub fn new(time: Time, battery_percent: Option<i128>, steps: Option<i128>) -> Result<Self, DataError> {
        let battery_percent =
            battery_percent.map(|value| u8::try_from(value).ok().filter(|v| *v <= 100).ok_or(DataError::BatteryPercent)).transpose()?;
        let steps = steps.map(|value| u64::try_from(value).map_err(|_| DataError::Steps)).transpose()?;
        Ok(Self { time, battery_percent, steps })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MetricPose<T> {
    pub layer_id: LayerId,
    pub pivot: PointMilli,
    pub anchor: PointMilli,
    pub value: Option<T>,
    pub visible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub hands: Vec<Pose>,
    pub digital: Option<DigitalPose>,
    pub battery: Option<MetricPose<u8>>,
    pub steps: Option<MetricPose<u64>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    capabilities: Capabilities,
    face_mode: FaceMode,
    bindings: Vec<Binding>,
}

impl Preview {
    /// Bind explicit roles only. Unknown roles remain unbound; conflicts fail closed.
    /// Input order is not paint order. Output order is canonical Hour, Minute, Second, Digital.
    pub fn bind(candidates: &[Candidate], capabilities: Capabilities, face_mode: FaceMode) -> Result<Self, BindError> {
        if candidates.len() > MAX_CANDIDATES {
            return Err(BindError::TooManyCandidates { count: candidates.len(), max: MAX_CANDIDATES });
        }
        let mut sorted = candidates.to_vec();
        sorted.sort_unstable_by_key(|candidate| candidate.layer_id);
        for pair in sorted.windows(2) {
            if pair[0].layer_id == pair[1].layer_id {
                return Err(BindError::DuplicateLayer(pair[0].layer_id));
            }
        }
        let mut bindings: Vec<Binding> = Vec::new();
        for candidate in sorted {
            let Some(role) = candidate.role else { continue };
            if !face_mode.allows(role) {
                return Err(BindError::RoleIncompatible { mode: face_mode, role });
            }
            if (role.uses_seconds() && !capabilities.seconds)
                || (role == Role::Battery && !capabilities.battery)
                || (role == Role::Steps && !capabilities.steps)
            {
                return Err(BindError::UnsupportedRole(role));
            }
            if bindings.iter().any(|binding| binding.role.class() == role.class()) {
                return Err(BindError::DuplicateRole(role.class()));
            }
            bindings.push(Binding { layer_id: candidate.layer_id, role, pivot: candidate.pivot, anchor: candidate.anchor });
        }
        if matches!(face_mode, FaceMode::Analog | FaceMode::Hybrid) {
            for hand in [HandRole::Hour, HandRole::Minute] {
                let required = RoleClass::Hand(hand);
                if !bindings.iter().any(|binding| binding.role.class() == required) {
                    return Err(BindError::MissingRole(required));
                }
            }
        }
        if matches!(face_mode, FaceMode::Digital | FaceMode::Hybrid)
            && !bindings.iter().any(|binding| binding.role.class() == RoleClass::DigitalClock)
        {
            return Err(BindError::MissingRole(RoleClass::DigitalClock));
        }
        bindings.sort_unstable_by_key(|binding| binding.role);
        Ok(Self { capabilities, face_mode, bindings })
    }

    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    pub fn face_mode(&self) -> FaceMode {
        self.face_mode
    }

    /// Pure, deterministic preview. AOD is a neutral policy: hide seconds and freeze finer
    /// components at the current minute. It is not a claim about a specific watch or its battery.
    pub fn frame(&self, time: Time, mode: Mode) -> Result<Frame, FrameError> {
        self.frame_data(PreviewData { time, battery_percent: None, steps: None }, mode)
    }

    pub fn frame_data(&self, data: PreviewData, mode: Mode) -> Result<Frame, FrameError> {
        let time = data.time;
        if mode == Mode::Aod && !self.capabilities.aod {
            return Err(FrameError::AodUnsupported);
        }
        let t = if mode == Mode::Aod { time.at_minute() } else { time };
        let mut frame = Frame { hands: Vec::new(), digital: None, battery: None, steps: None };
        for binding in &self.bindings {
            match binding.role {
                Role::Hand(role) => {
                    let visible = mode != Mode::Aod || role != HandRole::Second;
                    frame.hands.push(Pose {
                        layer_id: binding.layer_id,
                        role,
                        pivot: binding.pivot,
                        anchor: binding.anchor,
                        angle_microdeg: if visible { t.rotation(role) } else { 0 },
                        visible,
                    });
                }
                Role::Digital(format) => {
                    let seconds = mode == Mode::Active && format == DigitalFormat::HourMinuteSecond;
                    frame.digital = Some(DigitalPose {
                        layer_id: binding.layer_id,
                        pivot: binding.pivot,
                        anchor: binding.anchor,
                        hour: t.hour,
                        minute: t.minute,
                        second: if seconds { Some(t.second) } else { None },
                    });
                }
                Role::Battery => {
                    let value = if mode == Mode::Active { data.battery_percent } else { None };
                    frame.battery = Some(MetricPose {
                        layer_id: binding.layer_id,
                        pivot: binding.pivot,
                        anchor: binding.anchor,
                        value,
                        visible: value.is_some(),
                    });
                }
                Role::Steps => {
                    let value = if mode == Mode::Active { data.steps } else { None };
                    frame.steps = Some(MetricPose {
                        layer_id: binding.layer_id,
                        pivot: binding.pivot,
                        anchor: binding.anchor,
                        value,
                        visible: value.is_some(),
                    });
                }
            }
        }
        Ok(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPS: Capabilities = Capabilities { seconds: true, aod: true, battery: true, steps: true };
    const PIVOT: PointMilli = PointMilli { x: 30_000, y: 150_000 };
    const ANCHOR: PointMilli = PointMilli { x: 233_000, y: 233_000 };

    fn candidate(layer_id: u64, role: Option<HandRole>) -> Candidate {
        Candidate { layer_id: LayerId::from_u64(layer_id), role: role.map(Role::Hand), pivot: PIVOT, anchor: ANCHOR }
    }

    fn sample() -> [Candidate; 3] {
        [candidate(21, Some(HandRole::Second)), candidate(17, Some(HandRole::Hour)), candidate(9, Some(HandRole::Minute))]
    }

    fn preview() -> Preview {
        Preview::bind(&sample(), CAPS, FaceMode::Analog).unwrap()
    }

    fn angles(frame: &Frame) -> Vec<u32> {
        frame.hands.iter().map(|p| p.angle_microdeg).collect()
    }

    #[test]
    fn hour_minute_second_include_finer_components() {
        let f = preview().frame(Time::new(3, 15, 30, 0).unwrap(), Mode::Active).unwrap();
        assert_eq!(angles(&f), vec![97_750_000, 93_000_000, 180_000_000]);
        assert!(f.hands.iter().all(|p| p.visible));
        assert_eq!(f.hands.iter().map(|p| p.layer_id.get()).collect::<Vec<_>>(), vec![17, 9, 21]);
    }

    #[test]
    fn midnight_and_noon_identical_analog_angles() {
        let p = preview();
        let midnight = p.frame(Time::new(0, 0, 0, 0).unwrap(), Mode::Active).unwrap();
        let noon = p.frame(Time::new(12, 0, 0, 0).unwrap(), Mode::Active).unwrap();
        assert_eq!(midnight, noon);
        assert_eq!(angles(&noon), vec![0, 0, 0]);
    }

    #[test]
    fn millisecond_precision_and_day_wrap() {
        let p = preview();
        let f = p.frame(Time::new(0, 0, 0, 500).unwrap(), Mode::Active).unwrap();
        assert_eq!(angles(&f), vec![4_166, 50_000, 3_000_000]);
        let last = p.frame(Time::new(23, 59, 59, 999).unwrap(), Mode::Active).unwrap();
        assert_eq!(angles(&last), vec![359_999_991, 359_999_900, 359_994_000]);
        assert!(last.hands.iter().all(|pose| pose.angle_microdeg < 360_000_000));
    }

    #[test]
    fn rejects_invalid_civil_time() {
        assert_eq!(Time::new(24, 0, 0, 0), Err(TimeError::Hour));
        assert_eq!(Time::new(0, 60, 0, 0), Err(TimeError::Minute));
        assert_eq!(Time::new(0, 0, 60, 0), Err(TimeError::Second));
        assert_eq!(Time::new(0, 0, 0, 1000), Err(TimeError::Millisecond));
    }

    #[test]
    fn aod_hides_seconds_freezes_finer_components_and_keeps_geometry() {
        let p = preview();
        let a = p.frame(Time::new(3, 15, 1, 10).unwrap(), Mode::Aod).unwrap();
        let b = p.frame(Time::new(3, 15, 59, 999).unwrap(), Mode::Aod).unwrap();
        assert_eq!(a, b);
        assert_eq!(angles(&a), vec![97_500_000, 90_000_000, 0]);
        assert!(a.hands[0].visible && a.hands[1].visible && !a.hands[2].visible);
        assert!(a.hands.iter().all(|pose| pose.pivot == PIVOT && pose.anchor == ANCHOR));
    }

    #[test]
    fn separate_capabilities_reject_missing_aod_and_seconds() {
        let caps = Capabilities { seconds: false, aod: false, battery: false, steps: false };
        assert_eq!(Preview::bind(&sample(), caps, FaceMode::Analog), Err(BindError::UnsupportedRole(Role::Hand(HandRole::Second))));
        let p = Preview::bind(&sample()[1..], caps, FaceMode::Analog).unwrap();
        assert_eq!(p.frame(Time::new(0, 0, 0, 0).unwrap(), Mode::Aod), Err(FrameError::AodUnsupported));
        assert_eq!(p.frame(Time::new(0, 0, 0, 0).unwrap(), Mode::Active).unwrap().hands.len(), 2);
    }

    #[test]
    fn ambiguous_roles_and_duplicate_layer_ids_fail_closed() {
        let mut v = sample().to_vec();
        v.push(candidate(30, Some(HandRole::Hour)));
        assert_eq!(Preview::bind(&v, CAPS, FaceMode::Analog), Err(BindError::DuplicateRole(RoleClass::Hand(HandRole::Hour))));
        let mut v = sample().to_vec();
        v.push(candidate(9, None));
        assert_eq!(Preview::bind(&v, CAPS, FaceMode::Analog), Err(BindError::DuplicateLayer(LayerId::from_u64(9))));
    }

    #[test]
    fn untagged_layers_are_never_guessed_and_required_roles_are_checked() {
        let mut v = sample().to_vec();
        v.push(candidate(99, None));
        assert_eq!(Preview::bind(&v, CAPS, FaceMode::Analog).unwrap(), preview());
        assert_eq!(Preview::bind(&sample()[..1], CAPS, FaceMode::Analog), Err(BindError::MissingRole(RoleClass::Hand(HandRole::Hour))));
        assert_eq!(Preview::bind(&sample()[..2], CAPS, FaceMode::Analog), Err(BindError::MissingRole(RoleClass::Hand(HandRole::Minute))));
    }

    #[test]
    fn deterministic_order_and_no_document_or_preview_mutation() {
        let mut v = sample().to_vec();
        let untouched = v.clone();
        let p = Preview::bind(&v, CAPS, FaceMode::Analog).unwrap();
        assert_eq!(v, untouched);
        v.reverse();
        assert_eq!(Preview::bind(&v, CAPS, FaceMode::Analog).unwrap(), p);
        let before = p.clone();
        let t = Time::new(9, 48, 55, 123).unwrap();
        assert_eq!(p.frame(t, Mode::Active), p.frame(t, Mode::Active));
        let _ = p.frame(t, Mode::Aod);
        assert_eq!(p, before);
    }

    #[test]
    fn distinct_layer_pivots_and_shared_or_distinct_anchors_are_preserved() {
        let mut v = sample();
        v[0].pivot = PointMilli { x: 5, y: -9 };
        v[0].anchor = PointMilli { x: 0, y: 1 };
        let f = Preview::bind(&v, CAPS, FaceMode::Analog).unwrap().frame(Time::new(6, 0, 0, 0).unwrap(), Mode::Active).unwrap();
        assert_eq!(f.hands[2].pivot, v[0].pivot);
        assert_eq!(f.hands[2].anchor, v[0].anchor);
        assert_eq!(f.hands[1].pivot, PIVOT);
        assert_eq!(f.hands[1].anchor, ANCHOR);
    }

    fn digital(layer_id: u64, format: DigitalFormat) -> Candidate {
        Candidate { layer_id: LayerId::from_u64(layer_id), role: Some(Role::Digital(format)), pivot: PIVOT, anchor: ANCHOR }
    }

    #[test]
    fn digital_only_requires_no_hands_and_formats_24h_time() {
        let p = Preview::bind(&[digital(40, DigitalFormat::HourMinuteSecond)], CAPS, FaceMode::Digital).unwrap();
        assert_eq!(p.face_mode(), FaceMode::Digital);
        let midnight = p.frame(Time::new(0, 5, 9, 0).unwrap(), Mode::Active).unwrap();
        assert!(midnight.hands.is_empty());
        let d = midnight.digital.unwrap();
        assert_eq!(d.text(), "00:05:09");
        assert_eq!(d.layer_id.get(), 40);
        assert_eq!((d.pivot, d.anchor), (PIVOT, ANCHOR));
        let noon = p.frame(Time::new(12, 0, 0, 0).unwrap(), Mode::Active).unwrap();
        assert_eq!(noon.digital.unwrap().text(), "12:00:00");
    }

    #[test]
    fn digital_only_aod_suppresses_seconds_and_freezes() {
        let p = Preview::bind(&[digital(40, DigitalFormat::HourMinuteSecond)], CAPS, FaceMode::Digital).unwrap();
        let a = p.frame(Time::new(23, 59, 0, 0).unwrap(), Mode::Aod).unwrap();
        let b = p.frame(Time::new(23, 59, 59, 999).unwrap(), Mode::Aod).unwrap();
        assert_eq!(a, b);
        assert!(a.hands.is_empty());
        assert_eq!(a.digital.unwrap().text(), "23:59");
        assert_eq!(a.digital.unwrap().second, None);
    }

    #[test]
    fn mixed_requires_both_families_and_keeps_stable_ids() {
        let mut v = sample().to_vec();
        v.push(digital(4, DigitalFormat::HourMinute));
        let before = v.clone();
        let p = Preview::bind(&v, CAPS, FaceMode::Hybrid).unwrap();
        assert_eq!(v, before);
        let t = Time::new(3, 15, 30, 0).unwrap();
        let f = p.frame(t, Mode::Active).unwrap();
        assert_eq!(angles(&f), vec![97_750_000, 93_000_000, 180_000_000]);
        assert_eq!(f.hands.iter().map(|p| p.layer_id.get()).collect::<Vec<_>>(), vec![17, 9, 21]);
        assert_eq!(f.digital.unwrap().layer_id.get(), 4);
        assert_eq!(f.digital.unwrap().text(), "03:15");
        v.reverse();
        let reversed = Preview::bind(&v, CAPS, FaceMode::Hybrid).unwrap();
        assert_eq!(p, reversed);
        assert_eq!(p.frame(t, Mode::Active), reversed.frame(t, Mode::Active));
        assert_eq!(Preview::bind(&sample(), CAPS, FaceMode::Hybrid), Err(BindError::MissingRole(RoleClass::DigitalClock)));
        assert_eq!(
            Preview::bind(&[digital(4, DigitalFormat::HourMinute)], CAPS, FaceMode::Hybrid),
            Err(BindError::MissingRole(RoleClass::Hand(HandRole::Hour)))
        );
    }

    #[test]
    fn explicit_modes_reject_incompatible_roles_and_missing_digital() {
        let d = digital(1, DigitalFormat::HourMinute);
        assert_eq!(
            Preview::bind(&[d], CAPS, FaceMode::Analog),
            Err(BindError::RoleIncompatible { mode: FaceMode::Analog, role: Role::Digital(DigitalFormat::HourMinute) })
        );
        assert_eq!(
            Preview::bind(&sample(), CAPS, FaceMode::Digital),
            Err(BindError::RoleIncompatible { mode: FaceMode::Digital, role: Role::Hand(HandRole::Minute) })
        );
        assert_eq!(Preview::bind(&[], CAPS, FaceMode::Digital), Err(BindError::MissingRole(RoleClass::DigitalClock)));
    }

    #[test]
    fn digital_formats_conflict_as_one_semantic_role_and_ids_are_global() {
        let a = digital(1, DigitalFormat::HourMinute);
        let b = digital(2, DigitalFormat::HourMinuteSecond);
        assert_eq!(Preview::bind(&[a, b], CAPS, FaceMode::Digital), Err(BindError::DuplicateRole(RoleClass::DigitalClock)));
        let v = [a, candidate(1, Some(HandRole::Hour))];
        assert_eq!(Preview::bind(&v, CAPS, FaceMode::Hybrid), Err(BindError::DuplicateLayer(LayerId::from_u64(1))));
    }

    #[test]
    fn digital_seconds_capability_is_checked_before_preview() {
        let caps = Capabilities { seconds: false, aod: true, battery: true, steps: true };
        assert_eq!(
            Preview::bind(&[digital(1, DigitalFormat::HourMinuteSecond)], caps, FaceMode::Digital),
            Err(BindError::UnsupportedRole(Role::Digital(DigitalFormat::HourMinuteSecond)))
        );
        let p = Preview::bind(&[digital(1, DigitalFormat::HourMinute)], caps, FaceMode::Digital).unwrap();
        let f = p.frame(Time::new(3, 15, 30, 0).unwrap(), Mode::Active).unwrap();
        assert_eq!(f.digital.unwrap().text(), "03:15");
    }

    #[test]
    fn wide_time_values_are_checked_without_wraparound() {
        assert_eq!(Time::new(-1, 0, 0, 0), Err(TimeError::Hour));
        assert_eq!(Time::new(256, 0, 0, 0), Err(TimeError::Hour));
        assert_eq!(Time::new(0, i64::MAX, 0, 0), Err(TimeError::Minute));
        assert_eq!(Time::new(0, 0, -60, 0), Err(TimeError::Second));
        assert_eq!(Time::new(0, 0, 0, 65_536), Err(TimeError::Millisecond));
    }

    #[test]
    fn mixed_aod_hides_analog_and_digital_seconds_without_mutation() {
        let mut v = sample().to_vec();
        v.push(digital(41, DigitalFormat::HourMinuteSecond));
        let input_before = v.clone();
        let p = Preview::bind(&v, CAPS, FaceMode::Hybrid).unwrap();
        let before = p.clone();
        let f = p.frame(Time::new(23, 59, 59, 999).unwrap(), Mode::Aod).unwrap();
        assert!(!f.hands[2].visible);
        assert_eq!(f.hands[2].angle_microdeg, 0);
        assert_eq!(f.digital.unwrap().text(), "23:59");
        assert_eq!(p.frame(Time::new(23, 59, 0, 0).unwrap(), Mode::Aod).unwrap(), f);
        assert_eq!(v, input_before);
        assert_eq!(p, before);
    }

    fn metric(id: u64, role: Role) -> Candidate {
        Candidate { layer_id: LayerId::from_u64(id), role: Some(role), pivot: PIVOT, anchor: ANCHOR }
    }

    #[test]
    fn bounded_count_before_binding_and_wide_stable_ids() {
        let valid = [digital(u64::MAX, DigitalFormat::HourMinute)];
        let p = Preview::bind(&valid, CAPS, FaceMode::Digital).unwrap();
        assert_eq!(p.bindings()[0].layer_id.get(), u64::MAX);
        assert_eq!(LayerId::checked(i128::from(u64::MAX)), Ok(LayerId::from_u64(u64::MAX)));
        assert_eq!(LayerId::checked(-1), Err(InvalidLayerId));
        assert_eq!(LayerId::checked(i128::from(u64::MAX) + 1), Err(InvalidLayerId));
        let too_many = vec![valid[0]; MAX_CANDIDATES + 1];
        assert_eq!(
            Preview::bind(&too_many, CAPS, FaceMode::Digital),
            Err(BindError::TooManyCandidates { count: MAX_CANDIDATES + 1, max: MAX_CANDIDATES })
        );
        let mut at_limit = (0..MAX_CANDIDATES as u64 - 1).map(|id| candidate(id, None)).collect::<Vec<_>>();
        at_limit.push(valid[0]);
        assert!(Preview::bind(&at_limit, CAPS, FaceMode::Digital).is_ok());
    }

    #[test]
    fn typed_metrics_preserve_zero_unknown_bounds_and_aod_policy() {
        let v = [digital(1, DigitalFormat::HourMinute), metric(2, Role::Battery), metric(3, Role::Steps)];
        let p = Preview::bind(&v, CAPS, FaceMode::Digital).unwrap();
        let t = Time::new(13, 14, 15, 0).unwrap();
        let data = PreviewData::new(t, Some(0), Some(i128::from(u64::MAX))).unwrap();
        let active = p.frame_data(data, Mode::Active).unwrap();
        assert_eq!(active.battery.unwrap().value, Some(0));
        assert!(active.battery.unwrap().visible);
        assert_eq!(active.steps.unwrap().value, Some(u64::MAX));
        assert_eq!(active.steps.unwrap().layer_id.get(), 3);
        let unknown = p.frame(t, Mode::Active).unwrap();
        assert_eq!(unknown.battery.unwrap().value, None);
        assert!(!unknown.battery.unwrap().visible);
        let aod = p.frame_data(data, Mode::Aod).unwrap();
        assert_eq!(aod.battery.unwrap().value, None);
        assert!(!aod.steps.unwrap().visible);
        assert_eq!(aod.digital.unwrap().text(), "13:14");
        assert_eq!(PreviewData::new(t, Some(-1), None), Err(DataError::BatteryPercent));
        assert_eq!(PreviewData::new(t, Some(101), None), Err(DataError::BatteryPercent));
        assert_eq!(PreviewData::new(t, Some(100), Some(-1)), Err(DataError::Steps));
        assert_eq!(PreviewData::new(t, Some(100), Some(i128::from(u64::MAX) + 1)), Err(DataError::Steps));
    }

    #[test]
    fn metric_ambiguity_capability_and_layout_requirement_are_distinct() {
        let a = metric(10, Role::Battery);
        let b = metric(11, Role::Battery);
        assert_eq!(Preview::bind(&[a, b], CAPS, FaceMode::Digital), Err(BindError::DuplicateRole(RoleClass::Battery)));
        assert_eq!(Preview::bind(&[a], CAPS, FaceMode::Digital), Err(BindError::MissingRole(RoleClass::DigitalClock)));
        let caps = Capabilities { battery: false, ..CAPS };
        assert_eq!(Preview::bind(&[a], caps, FaceMode::Digital), Err(BindError::UnsupportedRole(Role::Battery)));
        assert_eq!(Preview::bind(&[a, metric(10, Role::Steps)], CAPS, FaceMode::Digital), Err(BindError::DuplicateLayer(LayerId::from_u64(10))));
    }
}
