use super::{MerchantGold, RESULT_BOUGHT, TomeQuantity, TradeCommand, TradeResult};
use d2_gs::merchant_trade::{ITEM_MODE_STORED, RESULT_REPAIRED, RESULT_SOLD};
use d2r_assets::item_catalog::ItemCode;

const TOME: TomeQuantity = TomeQuantity { id: 82, spawn: 1, scroll: "tsc", quantity: 18 };
const FULL: TomeQuantity = TomeQuantity { quantity: 20, ..TOME };
const RECEIPT: TradeResult = TradeResult { transaction_type: 5, result: RESULT_BOUGHT, unknown: 0, unit_guid: TOME.id, gold: 497_689 };

fn buy(multibuy: bool, gamble: bool) -> MerchantGold {
    MerchantGold {
        command: TradeCommand::Buy { npc: 13, item: 153, gamble, item_mode: ITEM_MODE_STORED, cost: 100, multibuy },
        code: ItemCode::new("tsc"),
        shown: Some(100),
        before: Some(497_889),
        bank: Some(1_000_000),
        tomes: if multibuy && !gamble { vec![TOME] } else { Vec::new() },
    }
}

#[test]
fn shift_refill_checks_the_quantity_gain_of_the_receipt_tome() {
    let mut sent = buy(true, false);
    sent.tomes.insert(0, TomeQuantity { id: 81, quantity: 1, ..TOME });
    assert_eq!(sent.movement(&RECEIPT, Some(FULL)), (Some(200), "match"));
    let one = TomeQuantity { quantity: 19, ..TOME };
    assert_eq!(sent.movement(&RECEIPT, Some(one)), (Some(200), "MISMATCH"));
    let cheaper = TradeResult { gold: 497_789, ..RECEIPT };
    assert_eq!(sent.movement(&cheaper, Some(one)), (Some(100), "match"));
    assert_eq!(sent.movement(&cheaper, Some(FULL)), (Some(100), "MISMATCH"));
    sent.before = Some(150);
    assert_eq!(sent.movement(&TradeResult { gold: 0, ..RECEIPT }, Some(FULL)), (Some(150), "bank paid part"));
}

#[test]
fn ambiguous_bulk_never_uses_the_debit_to_guess_units() {
    let mut sent = buy(true, false);
    let unknown = (Some(200), "bulk cost unclassified");
    // Reply before any update, no decoded quantity, loss, reused GUID, different book, or non-stack receipt.
    for after in [
        None,
        Some(TOME),
        Some(TomeQuantity { quantity: 17, ..TOME }),
        Some(TomeQuantity { spawn: 2, ..FULL }),
        Some(TomeQuantity { scroll: "isc", ..FULL }),
    ] {
        assert_eq!(sent.movement(&RECEIPT, after), unknown);
    }
    assert_eq!(sent.movement(&TradeResult { unit_guid: 81, ..RECEIPT }, Some(FULL)), unknown);
    assert_eq!(sent.movement(&TradeResult { transaction_type: 4, ..RECEIPT }, Some(FULL)), unknown);
    assert_eq!(sent.movement(&TradeResult { result: 12, ..RECEIPT }, Some(FULL)), unknown);
    sent.code = ItemCode::new("isc");
    assert_eq!(sent.movement(&RECEIPT, Some(FULL)), unknown);
    sent.tomes[0].scroll = "isc";
    assert_eq!(sent.movement(&RECEIPT, Some(TomeQuantity { scroll: "isc", ..FULL })), (Some(200), "match"));
    sent.tomes.clear();
    assert_eq!(sent.movement(&RECEIPT, Some(TomeQuantity { scroll: "isc", ..FULL })), unknown);
    assert_eq!(sent.movement(&TradeResult { gold: 497_789, ..RECEIPT }, None), (Some(100), "bulk cost unclassified"));
}

#[test]
fn single_buy_and_gamble_still_compare_the_shown_price() {
    let purchase = TradeResult { transaction_type: 4, unit_guid: 124, ..RECEIPT };
    for mut sent in [buy(false, false), buy(false, true), buy(true, true)] {
        assert_eq!(sent.movement(&purchase, None), (Some(200), "MISMATCH"));
        assert_eq!(sent.movement(&TradeResult { gold: 497_789, ..purchase }, None), (Some(100), "match"));
        sent.before = None;
        assert_eq!(sent.movement(&purchase, None), (None, "gold unknown"));
    }
}

#[test]
fn sale_and_repair_all_keep_their_gold_direction_and_unknowns() {
    let mut sent = buy(false, false);
    sent.before = Some(50);
    sent.command = TradeCommand::Sell { npc: 13, item: 82, item_mode: ITEM_MODE_STORED, shown_value: None };
    let sale = TradeResult { transaction_type: 3, result: RESULT_SOLD, gold: 150, ..RECEIPT };
    assert_eq!(sent.movement(&sale, None), (Some(100), "match"));
    assert_eq!(sent.movement(&TradeResult { gold: 149, ..sale }, None), (Some(99), "MISMATCH"));
    sent.shown = None;
    assert_eq!(sent.movement(&sale, None), (Some(100), "shown unknown"));
    sent.command = TradeCommand::RepairAll { npc: 13 };
    sent.shown = Some(100);
    let repair = TradeResult { transaction_type: 1, result: RESULT_REPAIRED, unit_guid: u32::MAX, gold: 0, ..RECEIPT };
    assert_eq!(sent.movement(&repair, None), (Some(50), "bank paid part"));
    sent.before = Some(100);
    assert_eq!(sent.movement(&repair, None), (Some(100), "match"));
}
