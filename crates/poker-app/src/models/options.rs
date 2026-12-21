/// Controls how showdown and pot distribution steps advance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PayoutPacing {
    /// Prompts once before reveals and once before pots, playing each stage at 2.5s.
    #[default]
    AutoSlow,
    /// Pauses and prompts for a click before every reveal, spotlight, and pot.
    StepByStep,
}

impl PayoutPacing {
    pub fn as_i32(self) -> i32 {
        match self {
            Self::AutoSlow => 0,
            Self::StepByStep => 1,
        }
    }

    pub fn from_i32(value: i32) -> Self {
        match value {
            1 => Self::StepByStep,
            _ => Self::AutoSlow,
        }
    }
}

/// Controls the deck shuffle animation played next to the dealer at the start of each hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShuffleStyle {
    /// Two-pass riffle shuffle at the dealer's side.
    #[default]
    Riffle,
    /// Crisp casino cut shuffle at the dealer's side.
    Cut,
    /// Multi-act Grand Shuffle from the Animation Viewer.
    Grand,
    /// Skip the shuffle animation and deal immediately.
    Off,
}

impl ShuffleStyle {
    pub fn as_i32(self) -> i32 {
        match self {
            Self::Riffle => 0,
            Self::Cut => 1,
            Self::Grand => 2,
            Self::Off => 3,
        }
    }

    pub fn from_i32(value: i32) -> Self {
        match value {
            1 => Self::Cut,
            2 => Self::Grand,
            3 => Self::Off,
            _ => Self::Riffle,
        }
    }
}

/// Shared user preferences editable from both the Launcher and Active Table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GameOptions {
    pub payout_pacing: PayoutPacing,
    pub shuffle_style: ShuffleStyle,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_round_trip_with_slint_ints() {
        assert_eq!(PayoutPacing::from_i32(PayoutPacing::AutoSlow.as_i32()), PayoutPacing::AutoSlow);
        assert_eq!(PayoutPacing::from_i32(PayoutPacing::StepByStep.as_i32()), PayoutPacing::StepByStep);
        assert_eq!(PayoutPacing::from_i32(99), PayoutPacing::AutoSlow);

        assert_eq!(ShuffleStyle::from_i32(ShuffleStyle::Riffle.as_i32()), ShuffleStyle::Riffle);
        assert_eq!(ShuffleStyle::from_i32(ShuffleStyle::Cut.as_i32()), ShuffleStyle::Cut);
        assert_eq!(ShuffleStyle::from_i32(ShuffleStyle::Grand.as_i32()), ShuffleStyle::Grand);
        assert_eq!(ShuffleStyle::from_i32(ShuffleStyle::Off.as_i32()), ShuffleStyle::Off);
        assert_eq!(ShuffleStyle::from_i32(42), ShuffleStyle::Riffle);
    }
}
