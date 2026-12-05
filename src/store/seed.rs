use serde::Deserialize;

use crate::domain::Offer;

pub const SEED_FETCHED_AT: &str = "2026-12-02";

const SEED_JSON: &str = include_str!("../../assets/seed.json");

#[derive(Deserialize)]
struct SeedFile {
    offers: Vec<Offer>,
}

pub fn seed_offers() -> Vec<Offer> {
    serde_json::from_str::<SeedFile>(SEED_JSON)
        .expect("bundled seed.json is valid")
        .offers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_has_seventeen_unique_offers() {
        let offers = seed_offers();
        assert_eq!(offers.len(), 17);
        let mut ids = std::collections::HashSet::new();
        for offer in &offers {
            assert!(ids.insert(offer.id.clone()), "duplicate id {}", offer.id);
            assert!(offer.amount > 0);
            assert!(!offer.unit.is_empty());
        }
    }

    #[test]
    fn seed_includes_cross_midnight_window() {
        let offers = seed_offers();
        let qoder = offers.iter().find(|o| o.id == "qoder-cn").unwrap();
        assert!(matches!(
            qoder.window,
            crate::domain::Window::DailyAt {
                hour: 10,
                minute: 0
            }
        ));
    }
}
