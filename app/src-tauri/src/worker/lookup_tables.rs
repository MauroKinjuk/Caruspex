use super::Worker;

impl Worker {
    /// The named lookup tables of the connected car, from the garage: the car
    /// the interface named for the own values, else the one with the VIN that
    /// was read. Empty when there is no such car or no garage.
    pub(super) fn lookup_tables(&self) -> caruspex_record::LookupTables {
        let Some(path) = &self.garage_path else {
            return Default::default();
        };
        let Ok(text) = std::fs::read_to_string(path) else {
            return Default::default();
        };
        let (cars, _) = crate::garage::parse(&text);
        let car = if self.own.car.is_empty() {
            cars.iter()
                .find(|c| !self.car_vin.is_empty() && c.vin == self.car_vin)
        } else {
            cars.iter()
                .find(|c| c.id == self.own.car || c.vin == self.own.car)
        };
        car.map(|c| c.lookup_tables.clone()).unwrap_or_default()
    }
}
