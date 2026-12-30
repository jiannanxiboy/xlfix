// Retain the earlier experiment's separate metadata lookup for comparison.
// Only worksheet observation is shared with the original experiment here.
#[derive(Default)]
pub(crate) struct Stream {
    budget: Option<Budget>,
    sheet: Option<Scan>,
    pub(crate) sheets: Vec<Sheet>,
}

impl crate::client::guard::Observer for Stream {
    fn start(&mut self, size: u64) {
        self.budget = Some(Budget::new(size));
    }

    fn part(&mut self, path: &str, size: u64) {
        self.sheet = Scan::new(path, size, self.sheets.len());
    }

    fn chunk(&mut self, data: &[u8]) {
        if let (Some(sheet), Some(budget)) = (&mut self.sheet, &mut self.budget) {
            budget.observe(sheet, data);
        }
    }

    fn finish_part(&mut self) {
        if let Some(sheet) = self.sheet.take() {
            self.sheets.push(sheet.finish());
        }
    }
}
