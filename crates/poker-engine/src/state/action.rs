//! Player actions, legal action bounds, and engine errors.

use std::fmt;

use crate::state::SeatId;

/// An action submitted by a player or bot on their turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerAction {
    Fold,
    Check,
    Call,
    /// Opening bet on a street with no existing bet (`amount` is the bet size).
    Bet(u64),
    /// Raise to a total street commitment of `to_amount` (`to_amount > current_bet`).
    Raise(u64),
}

impl fmt::Display for PlayerAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlayerAction::Fold => f.write_str("Fold"),
            PlayerAction::Check => f.write_str("Check"),
            PlayerAction::Call => f.write_str("Call"),
            PlayerAction::Bet(amt) => write!(f, "Bet {amt}"),
            PlayerAction::Raise(to) => write!(f, "Raise to {to}"),
        }
    }
}

/// Inclusive chip range `[min, max]` for a legal bet or raise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BetRange {
    pub min: u64,
    pub max: u64,
}

impl BetRange {
    pub const fn new(min: u64, max: u64) -> Self {
        Self { min, max }
    }

    pub const fn contains(self, amount: u64) -> bool {
        amount >= self.min && amount <= self.max
    }
}

/// Complete set of legal actions available to the currently acting seat.
///
/// Serves as the single source of truth for both UI betting controls and bot validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegalActions {
    pub can_fold: bool,
    pub can_check: bool,
    /// Additional chips required to call (capped at the player's stack), or `None` if nothing to call.
    pub call_amount: Option<u64>,
    /// Legal range for [`PlayerAction::Bet`] when no bet has been made on the current street.
    pub bet_range: Option<BetRange>,
    /// Legal total street commitment range for [`PlayerAction::Raise`] when facing a bet.
    pub raise_range: Option<BetRange>,
}

impl LegalActions {
    /// Validates whether `action` is legal under these bounds.
    pub fn validate(&self, action: PlayerAction) -> Result<(), EngineError> {
        match action {
            PlayerAction::Fold => {
                if self.can_fold {
                    Ok(())
                } else {
                    Err(EngineError::IllegalAction {
                        action,
                        reason: "cannot fold when checking is free",
                    })
                }
            }
            PlayerAction::Check => {
                if self.can_check {
                    Ok(())
                } else {
                    Err(EngineError::IllegalAction {
                        action,
                        reason: "cannot check when facing a bet",
                    })
                }
            }
            PlayerAction::Call => {
                if self.call_amount.is_some() {
                    Ok(())
                } else {
                    Err(EngineError::IllegalAction {
                        action,
                        reason: "nothing to call; check instead",
                    })
                }
            }
            PlayerAction::Bet(amount) => match self.bet_range {
                Some(range) if range.contains(amount) => Ok(()),
                Some(_) => Err(EngineError::IllegalAction {
                    action,
                    reason: "bet amount is outside the legal range",
                }),
                None => Err(EngineError::IllegalAction {
                    action,
                    reason: "betting is not allowed (facing a bet or no chips)",
                }),
            },
            PlayerAction::Raise(to_amount) => match self.raise_range {
                Some(range) if range.contains(to_amount) => Ok(()),
                Some(_) => Err(EngineError::IllegalAction {
                    action,
                    reason: "raise amount is outside the legal range",
                }),
                None => Err(EngineError::IllegalAction {
                    action,
                    reason: "raising is not allowed",
                }),
            },
        }
    }
}

/// Errors returned by the poker engine state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    InvalidConfig(String),
    HandAlreadyInProgress,
    NoActiveHand,
    TournamentFinished,
    NotYourTurn {
        expected: SeatId,
        got: SeatId,
    },
    IllegalAction {
        action: PlayerAction,
        reason: &'static str,
    },
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EngineError::InvalidConfig(msg) => write!(f, "invalid table config: {msg}"),
            EngineError::HandAlreadyInProgress => f.write_str("a hand is already in progress"),
            EngineError::NoActiveHand => f.write_str("no hand is currently in progress"),
            EngineError::TournamentFinished => f.write_str("tournament has already finished"),
            EngineError::NotYourTurn { expected, got } => {
                write!(f, "not seat {got}'s turn (expected seat {expected})")
            }
            EngineError::IllegalAction { action, reason } => {
                write!(f, "illegal action {action}: {reason}")
            }
        }
    }
}

impl std::error::Error for EngineError {}
