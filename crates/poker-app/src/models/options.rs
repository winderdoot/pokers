/// Controls how pot distribution steps advance after showdown or fold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PayoutPacing {
    /// Pause once to prompt before pot distribution, then animate each pot slowly
    /// (clicking skips one pot at a time).
    #[default]
    AutoSlow,
    /// Pause and prompt for a click before every individual pot.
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

/// Shared user preferences editable from both the Launcher and Active Table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GameOptions {
    pub payout_pacing: PayoutPacing,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payout_pacing_round_trips_with_slint_int() {
        assert_eq!(PayoutPacing::from_i32(PayoutPacing::AutoSlow.as_i32()), PayoutPacing::AutoSlow);
        assert_eq!(PayoutPacing::from_i32(PayoutPacing::StepByStep.as_i32()), PayoutPacing::StepByStep);
        assert_eq!(PayoutPacing::from_i32(99), PayoutPacing::AutoSlow);
    }
}
