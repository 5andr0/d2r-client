//! Native shared storage has no unit ids. Resolve one family at a time in a
//! private reducer, sharing the immutable catalog and consulting the player
//! only for occupied ids and worn set pieces.
use super::*;
use d2_items::item_stats::decode_stat_lists;
use d2_items::layout::d2r_item as native;
use d2_save::{layout::d2r_item_lists::Record, stash};
use d2_tables::SaveTables;
use std::io;

fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

impl LiveItems {
    /// Create once per confirmed bank, across all regular tabs. Handles are
    /// drawing keys only. Shared actions still use tab and top-left cell.
    pub fn shared_projector<'a>(&'a self, save: &'a dyn SaveTables) -> impl FnMut(&Record) -> io::Result<ItemView> + 'a {
        let mut scratch = Self::new_inner(self.catalog.clone(), &crate::server_stats::ServerColumns::Installed);
        let mut ids = (1..=u32::MAX).rev().filter(move |&id| self.get(id).is_none());
        let mut next = move || ids.next().ok_or_else(|| invalid("shared presentation handles exhausted"));
        let defs = save_defs(save, scratch.stat_tables.as_ref().map(|t| t.defs.as_ref()));
        move |record| {
            scratch.items.clear();
            scratch.socket_index.clear();
            let pos = record.item.stored.as_ref().ok_or_else(|| invalid("missing shared position"))?;
            let (x, y) = (pos.x, pos.y);
            let id = next()?;
            let item = instance(record, id, None, save, &defs)?;
            for child in &record.socketed {
                let key = next()?;
                let filler = instance(child, key, Some(id), save, &defs)?;
                // Preserve the stored column. The existing resolver leaves a
                // missing, duplicate or out-of-range slot unresolved.
                if let Some(pos) = &child.item.stored {
                    scratch.socket_index.insert(key, pos.x);
                }
                scratch.items.insert(key, filler);
            }
            let mut view = scratch
                .resolve_view(&item, Location::Bag { column: x, row: y }, &mut Vec::new())
                .ok_or_else(|| invalid("unknown shared item base or footprint"))?;
            view.usable = false;
            if let Some(tables) = &self.set_membership_tables {
                let local = self.items().filter(|i| self.player_id.is_some() && self.is_local(i));
                view.hover.set_membership = tables.for_item(&item, local, self.player_id.is_some() && self.inventory_loaded);
            }
            Ok(view)
        }
    }
}

// Use the native parser's columns for the save stream, independent of the
// selected live packet writer. Stat ids are nine bits, with 511 reserved.
fn save_defs(save: &dyn SaveTables, installed: Option<&StatDefs>) -> StatDefs {
    StatDefs::new((0..511).filter_map(|id| {
        let row = save.stat(id)?;
        Some((
            id,
            StatDef {
                // The decoder validates compound stat identities by installed name.
                name: installed.and_then(|defs| defs.get(id)).map(|d| d.name.clone()).unwrap_or_default(),
                save_bits: row.save_bits.try_into().ok()?,
                param_bits: row.save_param_bits.try_into().ok()?,
                save_add: row.save_add,
                val_shift: row.val_shift.try_into().ok()?,
            },
        ))
    }))
}

fn field<T>(value: Option<T>) -> TailField<T> {
    value.map_or(TailField::Absent, TailField::Value)
}

fn amount(save: &dyn SaveTables, id: u16, raw: u64) -> io::Result<i64> {
    let add = save.stat(id).ok_or_else(|| invalid("missing shared item stat columns"))?.save_add;
    i64::try_from(raw)
        .ok()
        .and_then(|n| n.checked_sub(add))
        .ok_or_else(|| invalid("invalid shared stat value"))
}

fn gold(value: Option<&native::GoldAmount>) -> io::Result<TailField<u32>> {
    value
        .map(|g| u32::try_from(g.amount).map_err(|_| invalid("invalid shared gold")))
        .transpose()
        .map(field)
}

// Reuse the complete-list decoder for grouped stats, parameters, signed
// save offsets, set bits and runewords. Only the list section is serialized.
// Never expose a partial decode or an unidentified item's saved modifiers.
fn stats(rest: &native::CompleteRest, flags: ItemFlags, save: &dyn SaveTables, defs: &StatDefs, tail: &mut ItemTail) -> ItemStats {
    use native::CompleteRestStats::*;
    if !flags.identified() {
        tail.stat_lists = StatLists::NotSent;
        return ItemStats::default();
    }
    let mut writer = native::Writer::default();
    let (start, mask, result) = match &rest.stats {
        PlainStatLists(lists) => (0, None, lists.write(&mut writer, save)),
        SetStatLists(lists) => (5, Some(lists.mask), lists.write(&mut writer, save)),
        NoCase => return ItemStats::default(),
    };
    tail.set_lists = field(mask);
    if result.is_err() {
        return ItemStats::default();
    }
    let decoded = decode_stat_lists(&writer.finish(), start, mask.unwrap_or(0), flags.has(ItemFlags::RUNEWORD), defs);
    if !lists_trusted(&decoded) {
        return ItemStats::default();
    }
    tail.stat_lists = if mask.unwrap_or(0) == 0 && decoded.lists.iter().all(|l| l.stats.is_empty()) {
        StatLists::Empty
    } else {
        StatLists::Present
    };
    decoded
}

fn quality(rest: &native::CompleteRest, identified: bool) -> (ItemQuality, WireNames, WireRow) {
    use native::CompleteRestQualityData as Q;
    let kind = match rest.quality {
        1 => ItemQuality::Inferior,
        2 => ItemQuality::Normal,
        3 => ItemQuality::Superior,
        4 => ItemQuality::Magic,
        5 => ItemQuality::Set,
        6 => ItemQuality::Rare,
        7 => ItemQuality::Unique,
        8 => ItemQuality::Crafted,
        9 => ItemQuality::Tempered,
        raw => ItemQuality::Other(raw),
    };
    let mut row = WireRow::NotDecoded;
    let names = match &rest.quality_data {
        Q::NormalData(_) => WireNames::Normal,
        Q::FileIndex(f) => WireNames::FileIndex {
            quality: rest.quality,
            index: f.index,
        },
        Q::QualityRow(q) => {
            if identified {
                row = if q.row == d2_items::items::NO_QUALITY_ROW {
                    WireRow::NoRow
                } else {
                    WireRow::Row(q.row)
                };
                WireNames::QualityRow
            } else {
                row = WireRow::NotSent;
                WireNames::NotSent
            }
        }
        Q::NoCase => WireNames::NotDecoded,
        _ if !identified => WireNames::NotSent,
        Q::Magic(m) => WireNames::Magic {
            prefix: m.prefix,
            suffix: m.suffix,
        },
        Q::Rare(r) => WireNames::Rare {
            prefix: r.name1,
            suffix: r.name2,
        },
        Q::Tempered(t) => WireNames::Tempered {
            prefix: t.name1,
            suffix: t.name2,
        },
    };
    (kind, names, row)
}

fn name(bytes: &[u8]) -> Vec<u8> {
    bytes.strip_suffix(&[0]).unwrap_or(bytes).to_vec()
}

fn instance(record: &Record, id: u32, parent: Option<u32>, save: &dyn SaveTables, defs: &StatDefs) -> io::Result<LiveItem> {
    let raw = &record.item;
    let flags = ItemFlags(raw.flags);
    let code = ItemCode::from_wire(&stash::item_code(raw)?).ok_or_else(|| invalid("invalid shared base code"))?;
    let (place, holder, last_action, mode) = match parent {
        Some(parent) if raw.mode == 6 && record.socketed.is_empty() => (
            Place::Socket { parent },
            Holder::Parent(parent),
            ItemAction::ItemInSocket,
            ItemMode::Socketed,
        ),
        None if raw.mode == 0 => {
            let pos = raw.stored.as_ref().ok_or_else(|| invalid("missing shared position"))?;
            (
                Place::Stash { x: pos.x, y: pos.y },
                Holder::Own,
                ItemAction::PutInContainer,
                ItemMode::Stored,
            )
        }
        _ => return Err(invalid("invalid shared item placement")),
    };
    let mut item = LiveItem {
        id,
        spawn: 0,
        code: Some(code),
        flags: Some(flags),
        place,
        holder,
        last_action,
        last_mode: Some(mode),
        ear_name: None,
        ear_owner: None,
        quality: None,
        inv_gfx: None,
        quality_row: WireRow::NotDecoded,
        names: WireNames::Normal,
        runeword: None,
        personal_name: None,
        tail: InstanceTail::Compact,
        compact_gold: TailField::NotDecoded,
        compact_quest_difficulty: TailField::NotDecoded,
    };
    let ear = match (&raw.compact, &raw.complete) {
        (Some(c), None) if flags.compact() && record.socketed.is_empty() => {
            if let Some(k) = &c.coded {
                item.compact_gold = gold(k.gold.as_ref())?;
                item.compact_quest_difficulty = field(k.quest_difficulty.map(|n| amount(save, 356, n)).transpose()?);
            }
            c.ear.as_ref()
        }
        (None, Some(b)) if !flags.compact() && usize::from(b.rest.n_socketed) == record.socketed.len() => {
            let r = &b.rest;
            let (kind, names, row) = quality(r, flags.identified());
            item.quality = Some(kind);
            item.names = names;
            item.quality_row = row;
            item.inv_gfx = r.gfx;
            if flags.identified() {
                item.runeword = r.runeword;
                item.personal_name = match &r.personal_name {
                    Some(native::CompleteRestPersonalName::Name7(n)) => Some(name(&n.chars)),
                    Some(native::CompleteRestPersonalName::Name8(n)) => Some(name(&n.chars)),
                    _ => None,
                };
            }
            // Advanced stash counts belong to Tab::projection, never to the
            // item's own quantity, even for an explicitly encoded zero.
            let mut tail = ItemTail {
                armor_class: field(r.armor_class.map(|n| amount(save, 31, n)).transpose()?),
                durability: match &r.durability {
                    Some(d) => TailField::Value(WireDurability {
                        max: amount(save, 73, d.max)?,
                        current: d.current.map(|n| amount(save, 72, n)).transpose()?,
                    }),
                    None => TailField::Absent,
                },
                gold: gold(r.gold.as_ref())?,
                quantity: field(r.quantity.or_else(|| r.counted.as_ref()?.quantity)),
                sockets: field(
                    r.sockets
                        .map(u8::try_from)
                        .transpose()
                        .map_err(|_| invalid("invalid shared socket count"))?,
                ),
                ..Default::default()
            };
            let stats = stats(r, flags, save, defs, &mut tail);
            item.tail = InstanceTail::Decoded {
                item_level: r.ilvl,
                sockets_filled: r.n_socketed,
                tail,
                stats,
            };
            r.ear.as_ref()
        }
        _ => return Err(invalid("invalid shared item body or socket count")),
    };
    if let Some(e) = ear {
        item.ear_owner = Some(HoverEarOwner {
            class: e.class,
            level: e.level,
        });
        item.ear_name = match &e.name {
            native::EarName::Name7(n) => Some(name(&n.chars)),
            native::EarName::Name8(n) => Some(name(&n.chars)),
            native::EarName::NoCase => None,
        };
    }
    Ok(item)
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2_tables::{BaseColumns, StatColumns};

    struct Columns;
    impl SaveTables for Columns {
        fn base(&self, _: [u8; 4]) -> Option<BaseColumns> {
            None
        }
        fn stat(&self, id: u16) -> Option<StatColumns> {
            let save_add = match id {
                31 => 10,
                39 => 50,
                72 | 73 => 0,
                _ => return None,
            };
            Some(StatColumns {
                save_bits: 8,
                save_add,
                ..Default::default()
            })
        }
    }

    fn complete() -> Record {
        use native::*;
        let rest = CompleteRest {
            quality: 7,
            quality_data: CompleteRestQualityData::QualityRow(QualityRow { row: 0 }),
            gfx: Some(2),
            ilvl: 67,
            armor_class: Some(24),
            durability: Some(Durability { max: 12, current: Some(0) }),
            counted: Some(CountedQuantity {
                present: true,
                quantity: Some(7),
            }),
            stats: CompleteRestStats::PlainStatLists(PlainStatLists {
                base: StatList {
                    stats: vec![
                        Stat {
                            id: 39,
                            value: Some(42),
                            ..Default::default()
                        },
                        Stat {
                            id: 511,
                            ..Default::default()
                        },
                    ],
                },
                runeword: None,
            }),
            ..Default::default()
        };
        Record {
            item: D2rItem {
                flags: ItemFlags::IDENTIFIED,
                stored: Some(StoredPos {
                    x: 7,
                    y: 8,
                    ..Default::default()
                }),
                complete: Some(CompleteBody {
                    code: u32::from_le_bytes(*b"cap "),
                    rest,
                }),
                ..Default::default()
            },
            socketed: Vec::new(),
        }
    }

    #[test]
    fn native_offsets_and_identity_are_visible_only_as_confirmed() {
        let mut record = complete();
        let defs = save_defs(&Columns, None);
        let item = instance(&record, 1, None, &Columns, &defs).unwrap();
        assert_eq!(
            (item.quality, item.quality_row, item.inv_gfx),
            (Some(ItemQuality::Unique), WireRow::Row(0), Some(2))
        );
        let InstanceTail::Decoded { tail, item_level, .. } = &item.tail else {
            panic!()
        };
        assert_eq!(
            (*item_level, tail.armor_class.value(), tail.quantity.value()),
            (67, Some(14), Some(7))
        );
        assert_eq!(tail.durability.value().unwrap().current, Some(0));
        let HoverField::Value(lists) = hover_stats(&item) else { panic!() };
        assert!(lists.complete);
        assert_eq!((lists.base[0].id, lists.base[0].value), (39, -8));
        let missing = instance(&record, 1, None, &Columns, &StatDefs::default()).unwrap();
        assert!(matches!(hover_stats(&missing), HoverField::Unknown));
        record.item.flags = 0;
        let hidden = instance(&record, 1, None, &Columns, &defs).unwrap();
        assert_eq!((hidden.quality_row, hidden.names), (WireRow::NotSent, WireNames::NotSent));
        assert!(matches!(hover_stats(&hidden), HoverField::Absent));
    }

    #[test]
    fn shared_draw_keys_skip_live_units_and_children_across_tabs() {
        let mut live = LiveItems::new_inner(
            Some(super::super::tests::socket_catalog()),
            &crate::server_stats::ServerColumns::Installed,
        );
        let mut record = complete();
        let occupied = instance(&record, u32::MAX, None, &Columns, &save_defs(&Columns, None)).unwrap();
        live.items.insert(occupied.id, occupied.clone());
        let mut project = live.shared_projector(&Columns);
        record.item.flags = 0;
        let hidden = project(&record).unwrap();
        assert_eq!(hidden.hover.identified, Some(false));
        assert_eq!(hidden.hover.item_level, Some(67));
        assert_eq!(hidden.hover.stats, HoverField::Absent);
        record.item.flags = ItemFlags::IDENTIFIED | ItemFlags::SOCKETED;
        let rest = &mut record.item.complete.as_mut().unwrap().rest;
        rest.ilvl = 30;
        rest.sockets = Some(2);
        rest.n_socketed = 1;
        assert!(project(&record).is_err());
        let mut child = Record::default();
        child.item.flags = ItemFlags::COMPACT_SAVE | ItemFlags::IDENTIFIED;
        child.item.mode = 6;
        child.item.stored = Some(native::StoredPos::default());
        child.item.compact = Some(native::CompactBody {
            coded: Some(native::CompactCoded {
                code: u32::from_le_bytes(*b"gcr "),
                ..Default::default()
            }),
            ..Default::default()
        });
        record.socketed.push(child);
        let first = project(&record).unwrap();
        assert_eq!(first.location, Location::Bag { column: 7, row: 8 });
        assert_eq!(first.size, [2, 2]);
        assert!(!first.usable);
        assert_eq!(first.hover.item_level, Some(30));
        assert_ne!(first.id, occupied.id);
        let HoverField::Value(slots) = &first.hover.socket_items else {
            panic!()
        };
        let [HoverSocketSlot::Filled(filler), HoverSocketSlot::Empty] = slots.as_slice() else {
            panic!()
        };
        assert_eq!(filler.id, first.id - 1);
        assert_eq!(filler.label, "Chipped Ruby");
        assert!(filler.art.is_some());
        let second = project(&record).unwrap();
        assert_eq!(second.id, first.id - 2);
        assert_eq!(live.items.len(), 1);
        assert_eq!(live.get(occupied.id), Some(&occupied));
        assert!(live.socket_index.is_empty());
    }

    #[test]
    fn stash_count_is_independent_of_counted_quantity() {
        let mut record = complete();
        for size in [None, Some(0), Some(1), Some(99)] {
            record.item.complete.as_mut().unwrap().rest.stash_stack = Some(native::StashStack {
                present: size.is_some(),
                size,
            });
            let item = instance(&record, 1, None, &Columns, &save_defs(&Columns, None)).unwrap();
            let InstanceTail::Decoded { tail, .. } = item.tail else { panic!() };
            assert_eq!(tail.quantity.value(), Some(7));
            assert_eq!(stash::stack_count(&record.item).unwrap(), size);
        }
    }
}
