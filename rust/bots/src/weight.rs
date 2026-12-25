//! Fuzzy weights (`be_ai_weight.c`): weight config parsing and
//! evaluation against an inventory array.
//!
//! A weight is a tree of separators: `switch (index) { case value:
//! return weight; ... default: return weight; }`, where a case body
//! can itself be a nested `switch` on another inventory index, and
//! a return can be `balance(weight, min, max)` instead of a plain
//! number. Evaluation interpolates linearly between the bracketing
//! cases; the default case (value [`MAX_INVENTORY_VALUE`]) never
//! interpolates, it wins outright once reached.
//!
//! Exact quirks preserved: when the inventory value equals a case
//! value and the next case is the default, the default weight wins
//! outright instead of the case's own weight
//! (`be_ai_weight.c:602-603`), so the common ownership idiom
//! `case 0: return 0; default: return 10;` yields 10 at inventory
//! 0; a `-` before a return value is discarded
//! and the magnitude used, despite the "negative value set to zero"
//! warning (`be_ai_weight.c:64-81`); `FuzzyWeightUndecided` evaluates
//! the *next* case's child deterministically while randomizing
//! everything else (`be_ai_weight.c:636`) and returns the plain
//! weight, unrandomized, past the last case
//! (`be_ai_weight.c:648`); interbreeding passes the second config's
//! child twice, ignoring the first's (`be_ai_weight.c:851`), and
//! raises `minweight` to the averaged weight instead of lowering it
//! (`be_ai_weight.c:865`).

extern crate alloc;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use script::{FileLoader, GlobalDefines, Source, TokenType};

use crate::config::{ConfigError, Reader, TT_INTEGER};

/// `WT_BALANCE` (`be_ai_weight.h`): separator return is a balance
/// triple rather than a plain weight.
pub const WT_BALANCE: i32 = 1;
/// `MAX_WEIGHTS` (`be_ai_weight.h`).
pub const MAX_WEIGHTS: usize = 128;
/// `MAX_INVENTORYVALUE` (`be_ai_weight.c:47`): the default case's
/// value, and the interpolation stop.
pub const MAX_INVENTORY_VALUE: i32 = 999999;
/// `MAX_WEIGHT_FILES` (`be_ai_weight.c:50`).
pub const MAX_WEIGHT_FILES: usize = 128;

/// One fuzzy separator, C `fuzzyseperator_t` (`be_ai_weight.h`).
/// `next` is the next case in the same switch, `child` the nested
/// switch for this case. For a plain return, `min_weight` and
/// `max_weight` equal `weight` (`be_ai_weight.c:107-108`).
#[derive(Clone, Debug, PartialEq)]
pub struct FuzzySeparator {
    pub index: i32,
    pub value: i32,
    pub ty: i32,
    pub weight: f32,
    pub min_weight: f32,
    pub max_weight: f32,
    pub child: Option<Box<FuzzySeparator>>,
    pub next: Option<Box<FuzzySeparator>>,
}

impl FuzzySeparator {
    fn new(index: i32, value: i32) -> FuzzySeparator {
        FuzzySeparator {
            index,
            value,
            ty: 0,
            weight: 0.0,
            min_weight: 0.0,
            max_weight: 0.0,
            child: None,
            next: None,
        }
    }

    fn inventory_value(&self, inventory: &[i32]) -> i32 {
        // C indexes inventory unchecked; the game always passes a
        // full inventory array. Out-of-range reads as 0 here.
        if self.index < 0 {
            0
        } else {
            inventory.get(self.index as usize).copied().unwrap_or(0)
        }
    }

    /// `FuzzyWeight_r` (`be_ai_weight.c:582`), iterative over `next`.
    fn eval(&self, inventory: &[i32]) -> f32 {
        let mut fs = self;
        loop {
            let value = fs.inventory_value(inventory);
            if value < fs.value {
                match &fs.child {
                    Some(child) => return child.eval(inventory),
                    None => return fs.weight,
                }
            }
            match &fs.next {
                Some(next) => {
                    if value < next.value {
                        let w1 = match &fs.child {
                            Some(child) => child.eval(inventory),
                            None => fs.weight,
                        };
                        let w2 = match &next.child {
                            Some(child) => child.eval(inventory),
                            None => next.weight,
                        };
                        // Default case: can't interpolate
                        // (be_ai_weight.c:602-603).
                        if next.value == MAX_INVENTORY_VALUE {
                            return w2;
                        }
                        let scale = (value - fs.value) as f32 / (next.value - fs.value) as f32;
                        return (1.0 - scale) * w1 + scale * w2;
                    }
                    fs = next;
                }
                None => return fs.weight,
            }
        }
    }

    /// `FuzzyWeightUndecided_r` (`be_ai_weight.c:619`): leaf weights
    /// are drawn uniformly from [min, max] via `random` (C
    /// `random()`, `q_shared.h:677`). Draw order matches C,
    /// including draws whose result is then discarded by the
    /// default-case return.
    fn eval_undecided(&self, inventory: &[i32], random: &mut dyn FnMut() -> f32) -> f32 {
        let mut fs = self;
        loop {
            let value = fs.inventory_value(inventory);
            if value < fs.value {
                match &fs.child {
                    Some(child) => return child.eval_undecided(inventory, random),
                    None => return fs.min_weight + random() * (fs.max_weight - fs.min_weight),
                }
            }
            match &fs.next {
                Some(next) => {
                    if value < next.value {
                        let w1 = match &fs.child {
                            Some(child) => child.eval_undecided(inventory, random),
                            None => fs.min_weight + random() * (fs.max_weight - fs.min_weight),
                        };
                        // C evaluates the next case's child with the
                        // deterministic FuzzyWeight_r here, not the
                        // undecided variant (be_ai_weight.c:636).
                        let w2 = match &next.child {
                            Some(child) => child.eval(inventory),
                            None => {
                                next.min_weight + random() * (next.max_weight - next.min_weight)
                            }
                        };
                        if next.value == MAX_INVENTORY_VALUE {
                            return w2;
                        }
                        let scale = (value - fs.value) as f32 / (next.value - fs.value) as f32;
                        return (1.0 - scale) * w1 + scale * w2;
                    }
                    fs = next;
                }
                // Past the last case C returns the plain weight,
                // unrandomized (be_ai_weight.c:648).
                None => return fs.weight,
            }
        }
    }

    /// `EvolveFuzzySeperator_r` (`be_ai_weight.c:718`): balance
    /// leaves mutate by `crandom() * range`, full range on a 1%
    /// leap, half range otherwise; bounds grow to contain the new
    /// weight. `crandom()` is `2.0 * (random() - 0.5)`
    /// (`q_shared.h:678`), consuming one draw.
    fn evolve(&mut self, random: &mut dyn FnMut() -> f32) {
        if let Some(child) = &mut self.child {
            child.evolve(random);
        } else if self.ty == WT_BALANCE {
            let range = self.max_weight - self.min_weight;
            if random() < 0.01 {
                self.weight += 2.0 * (random() - 0.5) * range;
            } else {
                self.weight += 2.0 * (random() - 0.5) * range * 0.5;
            }
            if self.weight < self.min_weight {
                self.min_weight = self.weight;
            } else if self.weight > self.max_weight {
                self.max_weight = self.weight;
            }
        }
        if let Some(next) = &mut self.next {
            next.evolve(random);
        }
    }

    /// `ScaleFuzzySeperator_r` (`be_ai_weight.c:756`):
    /// `weight = (max + min) * scale`, clamped into [min, max]. Note
    /// this is not `min + (max - min) * scale`; scale 0.5 gives the
    /// midpoint, scale 1 overshoots and clamps to max.
    fn scale(&mut self, scale: f32) {
        if let Some(child) = &mut self.child {
            child.scale(scale);
        } else if self.ty == WT_BALANCE {
            self.weight = (self.max_weight + self.min_weight) * scale;
            if self.weight < self.min_weight {
                self.weight = self.min_weight;
            } else if self.weight > self.max_weight {
                self.weight = self.max_weight;
            }
        }
        if let Some(next) = &mut self.next {
            next.scale(scale);
        }
    }

    /// `ScaleFuzzySeperatorBalanceRange_r` (`be_ai_weight.c:799`):
    /// shrink/grow [min, max] around their midpoint by `scale`.
    fn scale_balance_range(&mut self, scale: f32) {
        if let Some(child) = &mut self.child {
            child.scale_balance_range(scale);
        } else if self.ty == WT_BALANCE {
            let mid = (self.min_weight + self.max_weight) * 0.5;
            self.max_weight = mid + (self.max_weight - mid) * scale;
            self.min_weight = mid + (self.min_weight - mid) * scale;
            if self.max_weight < self.min_weight {
                self.max_weight = self.min_weight;
            }
        }
        if let Some(next) = &mut self.next {
            next.scale_balance_range(scale);
        }
    }

    /// `InterbreedFuzzySeperator_r` (`be_ai_weight.c:841`), quirks
    /// included: the child recursion passes `fs2`'s child as both
    /// parents (line 851), and `min_weight` is raised to the
    /// averaged weight when below it (line 865). Returns false on a
    /// shape mismatch, after whatever partial mutation already
    /// happened, as C does.
    fn interbreed(fs1: &FuzzySeparator, fs2: &FuzzySeparator, out: &mut FuzzySeparator) -> bool {
        if fs1.child.is_some() {
            match (&fs2.child, &mut out.child) {
                (Some(child2), Some(child_out)) => {
                    if !FuzzySeparator::interbreed(child2, child2, child_out) {
                        return false;
                    }
                }
                _ => return false,
            }
        } else if fs1.ty == WT_BALANCE {
            if fs2.ty != WT_BALANCE || out.ty != WT_BALANCE {
                return false;
            }
            out.weight = (fs1.weight + fs2.weight) / 2.0;
            if out.weight > out.max_weight {
                out.max_weight = out.weight;
            }
            if out.weight > out.min_weight {
                out.min_weight = out.weight;
            }
        }
        if let Some(next1) = &fs1.next {
            match (&fs2.next, &mut out.next) {
                (Some(next2), Some(next_out)) => {
                    if !FuzzySeparator::interbreed(next1, next2, next_out) {
                        return false;
                    }
                }
                _ => return false,
            }
        }
        true
    }
}

/// One named weight, C `weight_t` (`be_ai_weight.h`).
#[derive(Clone, Debug, PartialEq)]
pub struct Weight {
    pub name: String,
    pub first_separator: Option<Box<FuzzySeparator>>,
}

/// A parsed weight file, C `weightconfig_t` (`be_ai_weight.h`).
#[derive(Clone, Debug, PartialEq)]
pub struct WeightConfig {
    pub filename: String,
    pub weights: Vec<Weight>,
}

impl WeightConfig {
    /// `FindFuzzyWeight` (`be_ai_weight.c:563`): exact name match,
    /// -1 when absent.
    pub fn find(&self, name: &str) -> i32 {
        self.weights
            .iter()
            .position(|w| w.name == name)
            .map(|i| i as i32)
            .unwrap_or(-1)
    }

    /// `FuzzyWeight` (`be_ai_weight.c:656`). An out-of-range
    /// `weightnum` returns 0 (C reads out of bounds).
    pub fn fuzzy_weight(&self, inventory: &[i32], weightnum: i32) -> f32 {
        if weightnum < 0 {
            return 0.0;
        }
        match self
            .weights
            .get(weightnum as usize)
            .and_then(|w| w.first_separator.as_ref())
        {
            Some(fs) => fs.eval(inventory),
            None => 0.0,
        }
    }

    /// `FuzzyWeightUndecided` (`be_ai_weight.c:687`).
    pub fn fuzzy_weight_undecided(
        &self,
        inventory: &[i32],
        weightnum: i32,
        random: &mut dyn FnMut() -> f32,
    ) -> f32 {
        if weightnum < 0 {
            return 0.0;
        }
        match self
            .weights
            .get(weightnum as usize)
            .and_then(|w| w.first_separator.as_ref())
        {
            Some(fs) => fs.eval_undecided(inventory, random),
            None => 0.0,
        }
    }

    /// `ScaleWeight` (`be_ai_weight.c:778`): scale clamped to
    /// [0, 1]; only the first weight with the name is scaled.
    pub fn scale_weight(&mut self, name: &str, scale: f32) {
        let scale = scale.clamp(0.0, 1.0);
        for weight in &mut self.weights {
            if weight.name == name {
                if let Some(fs) = &mut weight.first_separator {
                    fs.scale(scale);
                }
                break;
            }
        }
    }

    /// `ScaleFuzzyBalanceRange` (`be_ai_weight.c:824`; the header
    /// declares it as `ScaleBalanceRange`, which is never defined):
    /// scale clamped to [0, 100], applied to every weight.
    pub fn scale_balance_range(&mut self, scale: f32) {
        let scale = scale.clamp(0.0, 100.0);
        for weight in &mut self.weights {
            if let Some(fs) = &mut weight.first_separator {
                fs.scale_balance_range(scale);
            }
        }
    }

    /// `EvolveWeightConfig` (`be_ai_weight.c:741`).
    pub fn evolve(&mut self, random: &mut dyn FnMut() -> f32) {
        for weight in &mut self.weights {
            if let Some(fs) = &mut weight.first_separator {
                fs.evolve(random);
            }
        }
    }

    /// `InterbreedWeightConfigs` (`be_ai_weight.c:888`): average
    /// this config and `other` into `out`, which must already have
    /// the same shape (in C it is a third parse of the same file).
    /// Unequal weight counts leave `out` untouched.
    pub fn interbreed(&self, other: &WeightConfig, out: &mut WeightConfig) {
        if self.weights.len() != other.weights.len() || self.weights.len() != out.weights.len() {
            return;
        }
        for i in 0..self.weights.len() {
            if let (Some(fs1), Some(fs2), Some(fsout)) = (
                &self.weights[i].first_separator,
                &other.weights[i].first_separator,
                &mut out.weights[i].first_separator,
            ) {
                // C ignores the per-weight result and continues.
                FuzzySeparator::interbreed(fs1, fs2, fsout);
            }
        }
    }
}

/// `ReadValue` (`be_ai_weight.c:59`): a number token's float value.
/// A leading `-` token is consumed with a warning and the following
/// number's magnitude is used as-is, so `return - 5;` yields 5.
fn read_value(reader: &mut Reader) -> Result<f32, ConfigError> {
    let mut token = reader.expect_any()?;
    if token.text == "-" {
        token = reader.expect_any()?;
    }
    if token.ty != TokenType::Number {
        return Err(reader.error(format!("invalid return value {}", token.text)));
    }
    Ok(token.float_value)
}

/// `ReadFuzzyWeight` (`be_ai_weight.c:90`): `balance(w, min, max);`
/// or a plain `w;` after a `return` the caller already consumed.
fn read_fuzzy_weight(reader: &mut Reader, fs: &mut FuzzySeparator) -> Result<(), ConfigError> {
    if reader.check_str("balance") {
        fs.ty = WT_BALANCE;
        reader.expect_str("(")?;
        fs.weight = read_value(reader)?;
        reader.expect_str(",")?;
        fs.min_weight = read_value(reader)?;
        reader.expect_str(",")?;
        fs.max_weight = read_value(reader)?;
        reader.expect_str(")")?;
    } else {
        fs.ty = 0;
        fs.weight = read_value(reader)?;
        fs.min_weight = fs.weight;
        fs.max_weight = fs.weight;
    }
    reader.expect_str(";")
}

/// `ReadFuzzySeperators_r` (`be_ai_weight.c:160`): parse
/// `(index) { case value: ... default: ... }` after a `switch` the
/// caller already consumed. A switch without a default gets an
/// appended default returning 0 (`be_ai_weight.c:264-275`).
fn read_separators(reader: &mut Reader) -> Result<Box<FuzzySeparator>, ConfigError> {
    reader.expect_str("(")?;
    let index = reader.expect_type(TokenType::Number, TT_INTEGER)?.int_value;
    reader.expect_str(")")?;
    reader.expect_str("{")?;
    let mut token = reader.expect_any()?;
    let mut separators: Vec<FuzzySeparator> = Vec::new();
    let mut found_default = false;
    loop {
        let is_default = token.text == "default";
        if !is_default && token.text != "case" {
            return Err(reader.error(format!("invalid name {}", token.text)));
        }
        let mut fs = FuzzySeparator::new(index, 0);
        if is_default {
            if found_default {
                return Err(reader.error("switch already has a default".to_string()));
            }
            fs.value = MAX_INVENTORY_VALUE;
            found_default = true;
        } else {
            fs.value = reader.expect_type(TokenType::Number, TT_INTEGER)?.int_value;
        }
        reader.expect_str(":")?;
        token = reader.expect_any()?;
        let new_indent = token.text == "{";
        if new_indent {
            token = reader.expect_any()?;
        }
        if token.text == "return" {
            read_fuzzy_weight(reader, &mut fs)?;
        } else if token.text == "switch" {
            fs.child = Some(read_separators(reader)?);
        } else {
            return Err(reader.error(format!("invalid name {}", token.text)));
        }
        if new_indent {
            reader.expect_str("}")?;
        }
        separators.push(fs);
        token = reader.expect_any()?;
        if token.text == "}" {
            break;
        }
    }
    if !found_default {
        separators.push(FuzzySeparator::new(index, MAX_INVENTORY_VALUE));
    }
    // Link the case list through `next`, in file order.
    let mut first: Option<Box<FuzzySeparator>> = None;
    for mut fs in separators.into_iter().rev() {
        fs.next = first;
        first = Some(Box::new(fs));
    }
    Ok(first.unwrap())
}

/// `ReadWeightConfig` (`be_ai_weight.c:285`) without the file cache:
/// parse `weight "name" { switch ... }` / `weight "name" { return
/// ...; }` definitions from an open script source. Past
/// [`MAX_WEIGHTS`] weights the rest of the file is ignored with a
/// warning (`be_ai_weight.c:342-346`).
pub fn parse_weight_config(
    source: &mut Source,
    loader: &mut dyn FileLoader,
    filename: &str,
) -> Result<WeightConfig, ConfigError> {
    let mut reader = Reader::new(source, loader);
    let mut config = WeightConfig {
        filename: filename.to_string(),
        weights: Vec::new(),
    };
    while let Some(token) = reader.next() {
        if token.text != "weight" {
            return Err(reader.error(format!("invalid name {}", token.text)));
        }
        if config.weights.len() >= MAX_WEIGHTS {
            break;
        }
        let name = reader.expect_type(TokenType::String, 0)?.text;
        let mut token = reader.expect_any()?;
        let new_indent = token.text == "{";
        if new_indent {
            token = reader.expect_any()?;
        }
        let first_separator = if token.text == "switch" {
            read_separators(&mut reader)?
        } else if token.text == "return" {
            let mut fs = FuzzySeparator::new(0, MAX_INVENTORY_VALUE);
            read_fuzzy_weight(&mut reader, &mut fs)?;
            Box::new(fs)
        } else {
            return Err(reader.error(format!("invalid name {}", token.text)));
        };
        if new_indent {
            reader.expect_str("}")?;
        }
        config.weights.push(Weight {
            name,
            first_separator: Some(first_separator),
        });
    }
    Ok(config)
}

/// Load and parse a weight file through the caller's loader. A
/// missing file is `Ok(None)`, matching the C NULL return
/// (`be_ai_weight.c:328-332`).
pub fn load_weight_config(
    loader: &mut dyn FileLoader,
    filename: &str,
) -> Result<Option<WeightConfig>, ConfigError> {
    let globals = GlobalDefines::new();
    let mut source = match Source::load(loader, filename, &globals) {
        Ok(source) => source,
        Err(script::Error::NotFound { .. }) => return Ok(None),
        Err(e) => {
            return Err(ConfigError {
                filename: filename.to_string(),
                line: 0,
                message: format!("{:?}", e),
            });
        }
    };
    parse_weight_config(&mut source, loader, filename).map(Some)
}

/// The cached weight files, C `weightFileList[MAX_WEIGHT_FILES]`
/// (`be_ai_weight.c:50-51`) as an owned value, addressed by slot.
///
/// One divergence: with `bot_reloadcharacters` set, C parses a
/// fresh config, does not cache it, and hands ownership to the
/// caller (`be_ai_weight.c:298, 437-440`). Here a reload parse is
/// stored in a fresh slot so it stays addressable by index; the
/// previously cached config remains in its slot either way.
pub struct WeightCache {
    slots: Vec<Option<WeightConfig>>,
}

impl Default for WeightCache {
    fn default() -> Self {
        Self::new()
    }
}

impl WeightCache {
    pub fn new() -> WeightCache {
        WeightCache {
            slots: vec![None; MAX_WEIGHT_FILES],
        }
    }

    pub fn get(&self, slot: usize) -> Option<&WeightConfig> {
        self.slots.get(slot).and_then(|s| s.as_ref())
    }

    pub fn get_mut(&mut self, slot: usize) -> Option<&mut WeightConfig> {
        self.slots.get_mut(slot).and_then(|s| s.as_mut())
    }

    /// `ReadWeightConfig` with caching (`be_ai_weight.c:298-324`):
    /// without `reload`, an already-cached filename returns its
    /// slot; a full table fails before the file is even opened.
    pub fn load(
        &mut self,
        loader: &mut dyn FileLoader,
        filename: &str,
        reload: bool,
    ) -> Option<usize> {
        let mut avail = None;
        for (i, slot) in self.slots.iter().enumerate() {
            match slot {
                None => {
                    if avail.is_none() {
                        avail = Some(i);
                    }
                }
                Some(config) => {
                    if !reload && config.filename == filename {
                        return Some(i);
                    }
                }
            }
        }
        let slot = avail?;
        let config = load_weight_config(loader, filename).ok()??;
        self.slots[slot] = Some(config);
        Some(slot)
    }

    /// `BotShutdownWeights` (`be_ai_weight.c:912`).
    pub fn shutdown(&mut self) {
        self.slots.fill(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::BTreeMap;

    struct MapLoader(BTreeMap<String, Vec<u8>>);
    impl FileLoader for MapLoader {
        fn load(&mut self, filename: &str) -> Option<Vec<u8>> {
            self.0.get(filename).cloned()
        }
    }

    fn load(text: &str) -> WeightConfig {
        let mut loader = MapLoader(
            [("w.c".to_string(), text.as_bytes().to_vec())]
                .into_iter()
                .collect(),
        );
        load_weight_config(&mut loader, "w.c").unwrap().unwrap()
    }

    // Inventory index 5 = shells, index 2 = health, say.
    const WEIGHTS: &str = "\
weight \"Rocket Launcher\"
{
    switch(5)
    {
        case 0: return 0;
        case 10: return 50;
        default: return 100;
    }
}
weight \"plain\"
{
    return balance(10, 5, 20);
}
weight \"nested\"
{
    switch(2)
    {
        case 50:
        {
            switch(5)
            {
                case 0: return 1;
                default: return 2;
            }
        }
        default: return 3;
    }
}
";

    fn inventory(pairs: &[(usize, i32)]) -> Vec<i32> {
        let mut inv = vec![0; 64];
        for &(i, v) in pairs {
            inv[i] = v;
        }
        inv
    }

    #[test]
    fn parse_and_find() {
        let config = load(WEIGHTS);
        assert_eq!(config.weights.len(), 3);
        // FindFuzzyWeight: exact match or -1 (be_ai_weight.c:563).
        assert_eq!(config.find("Rocket Launcher"), 0);
        assert_eq!(config.find("plain"), 1);
        assert_eq!(config.find("rocket launcher"), -1);
        assert_eq!(config.find("missing"), -1);
        // Balance triple stored as weight/min/max (be_ai_weight.c:92-101).
        let fs = config.weights[1].first_separator.as_ref().unwrap();
        assert_eq!(fs.ty, WT_BALANCE);
        assert_eq!((fs.weight, fs.min_weight, fs.max_weight), (10.0, 5.0, 20.0));
        assert_eq!(fs.value, MAX_INVENTORY_VALUE);
    }

    #[test]
    fn fuzzy_weight_interpolates_between_cases() {
        // be_ai_weight.c:586-611: below the first case value the
        // first weight; between cases linear interpolation; at or
        // past the last non-default case the default wins outright.
        let config = load(WEIGHTS);
        let w = |shells: i32| config.fuzzy_weight(&inventory(&[(5, shells)]), 0);
        assert_eq!(w(0), 0.0); // value < next.value=10, scale 0
        assert_eq!(w(5), 25.0); // scale (5-0)/(10-0) = 0.5
        assert_eq!(w(10), 100.0); // next is default: return w2
        assert_eq!(w(999), 100.0);
        // Plain return weight is inventory-independent.
        assert_eq!(config.fuzzy_weight(&inventory(&[]), 1), 10.0);
        // Out-of-range weight number reads as 0.
        assert_eq!(config.fuzzy_weight(&inventory(&[]), 7), 0.0);
        assert_eq!(config.fuzzy_weight(&inventory(&[]), -1), 0.0);
    }

    #[test]
    fn fuzzy_weight_nested_switch() {
        let config = load(WEIGHTS);
        // health < 50: child switch on shells; health >= 50 but
        // below default: default weight 3 (no interpolation into
        // default). be_ai_weight.c:588, 602-603.
        // Shells exactly 0 equals case 0, whose next case is the
        // default, so the default weight 2 wins over case 0's 1
        // (be_ai_weight.c:602-603); only negative shells reach 1.
        assert_eq!(config.fuzzy_weight(&inventory(&[(2, 10), (5, 0)]), 2), 2.0);
        assert_eq!(config.fuzzy_weight(&inventory(&[(2, 10), (5, -1)]), 2), 1.0);
        assert_eq!(config.fuzzy_weight(&inventory(&[(2, 10), (5, 3)]), 2), 2.0);
        assert_eq!(config.fuzzy_weight(&inventory(&[(2, 50), (5, 0)]), 2), 3.0);
        assert_eq!(config.fuzzy_weight(&inventory(&[(2, 200)]), 2), 3.0);
    }

    #[test]
    fn switch_without_default_gets_zero_default() {
        // be_ai_weight.c:264-275: appended default returns 0, and
        // reaching it beats interpolating (be_ai_weight.c:602).
        let config = load("weight \"x\" { switch(5) { case 0: return 10; case 10: return 20; } }");
        let w = |v: i32| config.fuzzy_weight(&inventory(&[(5, v)]), 0);
        assert_eq!(w(5), 15.0);
        assert_eq!(w(10), 0.0);
        assert_eq!(w(50), 0.0);
    }

    #[test]
    fn negative_return_value_keeps_magnitude() {
        // ReadValue discards '-' and uses the magnitude
        // (be_ai_weight.c:64-81), despite its warning text.
        let config = load("weight \"x\" { return - 5; }");
        assert_eq!(config.fuzzy_weight(&inventory(&[]), 0), 5.0);
    }

    #[test]
    fn parse_errors() {
        let mut loader = MapLoader(
            [(
                "w.c".to_string(),
                b"weight \"x\" { switch(5) { default: return 1; default: return 2; } }".to_vec(),
            )]
            .into_iter()
            .collect(),
        );
        // Second default: be_ai_weight.c:187-192.
        assert!(load_weight_config(&mut loader, "w.c").is_err());
        let mut loader = MapLoader(
            [("w.c".to_string(), b"item \"x\" { return 1; }".to_vec())]
                .into_iter()
                .collect(),
        );
        assert!(load_weight_config(&mut loader, "w.c").is_err());
        // Missing file: Ok(None).
        assert!(load_weight_config(&mut loader, "nope.c").unwrap().is_none());
    }

    #[test]
    fn undecided_draws_from_balance_range() {
        // be_ai_weight.c:623-626: min + random() * (max - min).
        let config = load(WEIGHTS);
        let mut draws = [0.5f32].into_iter();
        let mut random = move || draws.next().unwrap();
        // "plain" is balance(10, 5, 20), index 0 value MAX: the
        // inventory value is below it, so the leaf draw applies.
        assert_eq!(
            config.fuzzy_weight_undecided(&inventory(&[]), 1, &mut random),
            5.0 + 0.5 * 15.0
        );
    }

    #[test]
    fn undecided_next_child_is_deterministic() {
        // be_ai_weight.c:636: the next case's child goes through
        // FuzzyWeight_r, so no draw is consumed for it; w1's draw
        // still happens first (lines 633-637) even though the
        // default return discards it.
        let config = load(
            "weight \"x\" { switch(2) { \
                case 50: return balance(0, 0, 100); \
                default: { switch(5) { case 0: return 7; default: return 9; } } \
            } }",
        );
        let mut count = 0;
        let mut random = || {
            count += 1;
            0.5
        };
        // health=60: between case 50 and default. w1 = draw 50,
        // w2 = deterministic child = 9 (shells 3 >= 0, default).
        // Default next: return w2. Exactly one draw consumed.
        let v = config.fuzzy_weight_undecided(&inventory(&[(2, 60), (5, 3)]), 0, &mut random);
        assert_eq!(v, 9.0);
        assert_eq!(count, 1);
    }

    #[test]
    fn scale_weight_and_balance_range() {
        // ScaleWeight clamps scale to [0,1] (be_ai_weight.c:782-783);
        // leaf weight = (max+min)*scale clamped (lines 765-768).
        let mut config = load(WEIGHTS);
        config.scale_weight("plain", 0.5);
        let fs = config.weights[1].first_separator.as_ref().unwrap();
        assert_eq!(fs.weight, 12.5); // (20+5)*0.5, the midpoint
        config.scale_weight("plain", 1.0);
        let fs = config.weights[1].first_separator.as_ref().unwrap();
        assert_eq!(fs.weight, 20.0); // (20+5)*1 = 25 clamped to max
        config.scale_weight("plain", 0.0);
        let fs = config.weights[1].first_separator.as_ref().unwrap();
        assert_eq!(fs.weight, 5.0); // 0 clamped up to min
        // Unknown name: no-op. Plain (non-balance) leaves untouched.
        config.scale_weight("missing", 0.5);
        assert_eq!(config.fuzzy_weight(&inventory(&[(5, 5)]), 0), 25.0);

        // ScaleFuzzyBalanceRange: [5,20] mid 12.5, scale 0.5 ->
        // [8.75, 16.25] (be_ai_weight.c:807-810).
        let mut config = load(WEIGHTS);
        config.scale_balance_range(0.5);
        let fs = config.weights[1].first_separator.as_ref().unwrap();
        assert_eq!((fs.min_weight, fs.max_weight), (8.75, 16.25));
        // Scale clamps at 100 (line 829): range explodes around mid.
        config.scale_balance_range(1000.0);
        let fs = config.weights[1].first_separator.as_ref().unwrap();
        assert_eq!(fs.max_weight, 12.5 + (16.25 - 12.5) * 100.0);
    }

    #[test]
    fn evolve_mutates_balance_leaves() {
        // be_ai_weight.c:727-731: random() >= 0.01 takes the half
        // step weight += crandom() * range * 0.5; bounds grow.
        let mut config = load("weight \"x\" { return balance(10, 5, 20); }");
        // Draws: leap test 0.5 (no leap), crandom draw 1.0 ->
        // crandom = 1.0, step = 1.0 * 15 * 0.5 = 7.5.
        let mut draws = [0.5f32, 1.0].into_iter();
        let mut random = move || draws.next().unwrap();
        config.evolve(&mut random);
        let fs = config.weights[0].first_separator.as_ref().unwrap();
        assert_eq!(fs.weight, 17.5);
        assert_eq!((fs.min_weight, fs.max_weight), (5.0, 20.0));

        // Leap: random() < 0.01, full range step; weight past max
        // raises max to the weight.
        let mut config = load("weight \"x\" { return balance(19, 5, 20); }");
        let mut draws = [0.001f32, 1.0].into_iter();
        let mut random = move || draws.next().unwrap();
        config.evolve(&mut random);
        let fs = config.weights[0].first_separator.as_ref().unwrap();
        assert_eq!(fs.weight, 34.0);
        assert_eq!(fs.max_weight, 34.0);
    }

    #[test]
    fn interbreed_averages_with_c_quirks() {
        // be_ai_weight.c:863-865: out weight is the average; max
        // rises to it if below, and min also rises to it (line 865
        // tests > where < was meant), collapsing the range upward.
        let a = load("weight \"x\" { return balance(10, 5, 20); }");
        let b = load("weight \"x\" { return balance(20, 5, 20); }");
        let mut out = load("weight \"x\" { return balance(0, 5, 20); }");
        a.interbreed(&b, &mut out);
        let fs = out.weights[0].first_separator.as_ref().unwrap();
        assert_eq!(fs.weight, 15.0);
        assert_eq!(fs.min_weight, 15.0);
        assert_eq!(fs.max_weight, 20.0);

        // Unequal counts: out untouched (be_ai_weight.c:893-898).
        let mut out = load("weight \"x\" { return balance(0, 5, 20); } weight \"y\" { return 1; }");
        a.interbreed(&b, &mut out);
        let fs = out.weights[0].first_separator.as_ref().unwrap();
        assert_eq!(fs.weight, 0.0);
    }

    #[test]
    fn weight_cache_dedupes_by_filename() {
        let mut loader = MapLoader(
            [("w.c".to_string(), WEIGHTS.as_bytes().to_vec())]
                .into_iter()
                .collect(),
        );
        let mut cache = WeightCache::new();
        let first = cache.load(&mut loader, "w.c", false).unwrap();
        assert_eq!(cache.load(&mut loader, "w.c", false), Some(first));
        // Reload parses fresh into a new slot.
        let reloaded = cache.load(&mut loader, "w.c", true).unwrap();
        assert_ne!(reloaded, first);
        assert_eq!(cache.get(first).unwrap().weights.len(), 3);
        assert!(cache.load(&mut loader, "missing.c", false).is_none());
        cache.shutdown();
        assert!(cache.get(first).is_none());
    }
}
