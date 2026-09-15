-- Cached per-item valuations (docs/SPEC.md §3, §8 M4c). `item_hash` is an
-- FNV-1a hash (services::valuation::item_hash) over the item's
-- skyblock_id + a canonical sort of its raw ExtraAttributes -- same item and
-- modifier state always hashes the same way, so identical items share a
-- cache row regardless of which inventory slot they came from.
--
-- `price_epoch` is the last bazaar-sweep timestamp (meta.last_bazaar_sweep,
-- services::valuation::current_price_epoch) at the time this row was
-- computed -- a cached valuation is treated as stale once a newer sweep has
-- completed, regardless of which specific price source (bazaar/BIN/sale
-- median/NPC) actually priced any one component. Old (item_hash, epoch)
-- pairs are never deleted here; they simply stop being the current epoch
-- and are naturally superseded on the next lookup miss.
--
-- `breakdown_json`/`unpriced_json` store the full `Vec<ValuationModifier>` /
-- `Vec<UnpricedModifier>` verbatim, so a cache hit reconstructs the entire
-- `ItemValuation` without recomputing anything.
CREATE TABLE IF NOT EXISTS item_valuations (
    item_hash TEXT NOT NULL,
    price_epoch INTEGER NOT NULL,
    base REAL,
    total REAL NOT NULL,
    breakdown_json TEXT NOT NULL,
    unpriced_json TEXT NOT NULL,
    computed_at INTEGER NOT NULL,
    PRIMARY KEY (item_hash, price_epoch)
);
