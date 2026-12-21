//! Concrete poker bots (pure-Rust heuristic archetypes + OpenRouter LLM integration).
//!
//! All bots interact with `poker-engine` solely through [`poker_engine::Bot`] and
//! the sanitized [`poker_engine::PlayerView`] -> [`poker_engine::PlayerAction`] boundary.

pub mod archetypes;
pub mod basic;
pub mod catalog;
pub mod env_config;
pub mod helpers;
pub mod openrouter;
pub mod parser;
pub mod prompt;

pub use archetypes::{
    EquitySharkBot, ManiacBot, NitBot, PushFoldBot, TiltBot, TrapperBot,
};
pub use basic::{CallingStationBot, RandomBot, TightAggressiveBot};
pub use catalog::{
    FreeModelEntry, ModelTier, OPENROUTER_FREE_ROUTER, default_free_models, fetch_free_models,
};
pub use env_config::{
    ApiKeyStatus, DEFAULT_API_KEY_NAME, DEFAULT_ENV_FILE_PATH, EnvKeyConfig, resolve_api_key,
};
pub use openrouter::{LlmStreamUpdate, OpenRouterRequest, decide_with_openrouter};
pub use parser::LlmDecision;
pub use prompt::LlmPersona;

#[cfg(test)]
mod tests {
    use poker_engine::{
        BlindLevel, BlindSchedule, Bot, ForcedBets, GameEvent, PlayerAction, Table, TableConfig,
        TablePhase, TexasHoldem, run_tournament,
    };
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    use super::*;

    fn turbo_schedule() -> BlindSchedule {
        BlindSchedule::new(vec![
            BlindLevel {
                hands_per_level: Some(8),
                forced_bets: ForcedBets::blinds(10, 20),
            },
            BlindLevel {
                hands_per_level: Some(8),
                forced_bets: ForcedBets::with_ante(25, 50, 5),
            },
            BlindLevel {
                hands_per_level: Some(8),
                forced_bets: ForcedBets::with_ante(50, 100, 10),
            },
            BlindLevel {
                hands_per_level: None,
                forced_bets: ForcedBets::with_ante(100, 200, 25),
            },
        ])
    }

    fn all_nine_bots() -> (Vec<String>, Vec<Box<dyn Bot>>) {
        let names = vec![
            "Tight".into(),
            "Station".into(),
            "Random".into(),
            "Maniac".into(),
            "Nit".into(),
            "Trapper".into(),
            "Shark".into(),
            "Shover".into(),
            "Tilt".into(),
        ];
        let bots: Vec<Box<dyn Bot>> = vec![
            Box::new(TightAggressiveBot::new("Tight")),
            Box::new(CallingStationBot::new("Station")),
            Box::new(RandomBot::new("Random")),
            Box::new(ManiacBot::new("Maniac")),
            Box::new(NitBot::new("Nit")),
            Box::new(TrapperBot::new("Trapper")),
            Box::new(EquitySharkBot::new("Shark")),
            Box::new(PushFoldBot::new("Shover")),
            Box::new(TiltBot::new("Tilt")),
        ];
        (names, bots)
    }

    #[test]
    fn all_nine_bots_conserve_chips_and_finish_deterministically() {
        let starting_stack = 500u64;
        let expected_total = starting_stack * 9;

        for seed in 0..12u64 {
            let (names, mut bots) = all_nine_bots();
            let config = TableConfig {
                variant: TexasHoldem::no_limit(),
                player_names: names,
                starting_stack,
                blind_schedule: turbo_schedule(),
            };
            let result =
                run_tournament(config, &mut bots, seed, Some(5_000), |_| {}).expect("tournament");
            assert_eq!(result.standings.len(), 9);
            let final_sum: u64 = result.standings.iter().map(|s| s.final_stack).sum();
            assert_eq!(final_sum, expected_total, "chip leak on seed {seed}");
        }
    }

    #[test]
    fn maniac_raises_significantly_more_often_than_nit() {
        let mut maniac_aggr = 0usize;
        let mut nit_aggr = 0usize;

        for seed in 0..10u64 {
            let config = TableConfig {
                variant: TexasHoldem::no_limit(),
                player_names: vec!["Maniac".into(), "Nit".into()],
                starting_stack: 1000,
                blind_schedule: turbo_schedule(),
            };
            let mut bots: Vec<Box<dyn Bot>> = vec![
                Box::new(ManiacBot::new("Maniac")),
                Box::new(NitBot::new("Nit")),
            ];
            let _ = run_tournament(config, &mut bots, seed, Some(500), |ev| {
                if let GameEvent::ActionTaken { seat, action, .. } = ev
                    && matches!(action, PlayerAction::Bet(_) | PlayerAction::Raise(_))
                {
                    if *seat == 0 {
                        maniac_aggr += 1;
                    } else {
                        nit_aggr += 1;
                    }
                }
            });
        }
        assert!(
            maniac_aggr > nit_aggr * 2,
            "expected Maniac ({maniac_aggr}) to be much more aggressive than Nit ({nit_aggr})"
        );
    }

    #[test]
    fn tilt_bot_increases_tilt_after_losing_chips() {
        let mut rng = StdRng::seed_from_u64(7);
        let mut table = Table::new(TableConfig {
            variant: TexasHoldem::no_limit(),
            player_names: vec!["Tilt".into(), "Station".into()],
            starting_stack: 1000,
            blind_schedule: BlindSchedule::fixed(ForcedBets::blinds(50, 100)),
        })
        .expect("table");

        let mut tilt_bot = TiltBot::new("Tilt");
        let mut station = CallingStationBot::new("Station");
        let mut max_tilt = 0.0f32;

        for _ in 0..15 {
            if matches!(table.phase(), TablePhase::Finished { .. }) {
                break;
            }
            if table.phase() == TablePhase::BetweenHands {
                let _ = table.start_hand(&mut rng);
            }
            while let TablePhase::AwaitingAction(seat) = table.phase() {
                let view = table.player_view(seat);
                let action = if seat == 0 {
                    let a = tilt_bot.decide(&view, &mut rng);
                    max_tilt = max_tilt.max(tilt_bot.tilt_level());
                    a
                } else {
                    station.decide(&view, &mut rng)
                };
                let _ = table.apply_action(seat, action);
            }
        }
        assert!(
            max_tilt > 0.0,
            "TiltBot should accumulate tilt after losing blinds/pots"
        );
    }
}
