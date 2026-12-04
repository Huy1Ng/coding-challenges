/*! Spec 2.4, Merger Day: the one change of addressing, on mapping.csv's `effective_from`. `MergerDate` marks the day and answers only for the dates a path splits on, one method each; `AddressScheme` is its answer, the side a stage matches on. Where a depot sits on each side is space, not time: `geo::Depot`.
 */

use time::Date;

use super::fuel::EffectiveOrderDate;

/// The address scheme in force on a day (spec 2.4): the old one (63 provinces, with districts) before the merger, the new one (34 provinces, wards of the mapping) from it on. It says which of a depot's two provinces applies. `MergerDate` gives it: the order date picks the checks and the order day's hub (`pricing::check`, `fit`), each pickup day the hub it takes room in (`hub`).
#[derive(PartialEq, Eq, Debug)]
pub enum AddressScheme {
    Old,
    New,
}

/// The merger date (spec 2.4): mapping.csv's `effective_from`, the one day the addressing changes. A marker, not a schedule: nothing outside reads the date. It answers only for the dates a path splits on, one method each, so each split can be traced to its stage.
#[derive(Debug)]
pub struct MergerDate(Date);

impl MergerDate {
    pub fn new(day: Date) -> MergerDate {
        MergerDate(day)
    }

    /// The scheme an order is checked and fitted under: its order date's (spec 2.4 rules 1–3, 2.3). An order dated before the merger keeps the old one, however late it is picked up.
    pub fn scheme(&self, day: &EffectiveOrderDate) -> AddressScheme {
        let MergerDate(merger) = self;
        if &Date::from(day) < merger { AddressScheme::Old } else { AddressScheme::New }
    }

    /// The scheme of pickups from `from` on, and the day the next period starts (`None`: no next period): the walk for room takes it period by period, so an order that slips past the merger takes room in its new hub (spec 2.4 rule 6).
    pub fn pickup_period(&self, from: Date) -> (AddressScheme, Option<Date>) {
        let &MergerDate(merger) = self;
        if from < merger { (AddressScheme::Old, Some(merger)) } else { (AddressScheme::New, None) }
    }
}
