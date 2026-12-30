//! Assign byte ranges to name actions using the same policy as plan counts.
use super::{Metrics, Names, Ranges};
use crate::xml::WB;
use crate::{DeadNames, Diagnosis, Finding, Plan, rules};
use anyhow::{Result, ensure};
use std::ops::Range;

#[derive(Default)]
pub(in crate::xml) struct Edits {
    regular: Ranges,
    single: Ranges,
    unused: Ranges,
}

impl Edits {
    pub(in crate::xml) fn collect(mut names: Names, metrics: &mut Metrics) -> Self {
        let unused = names.finish_unused(metrics);
        let (regular, single) = names.finish(metrics);
        Self {
            regular,
            single,
            unused,
        }
    }

    pub(in crate::xml) fn report(&self, d: &mut Diagnosis) {
        if let Some(f) = dead_finding(&d.metrics, DeadNames::Default) {
            d.record(rules::DEAD_NAMES, f);
        }
        if self.unused.is_empty() {
            return;
        }
        for (label, ranges) in [("regular", &self.regular), ("single", &self.single)] {
            let overlap = ranges
                .iter()
                .filter(|r| contains_range(&self.unused, r))
                .count();
            d.metrics
                .insert(format!("unused_names_overlap_{label}"), overlap);
        }
        if let Some(f) = unused_finding(&d.metrics, DeadNames::Default) {
            d.record(rules::UNUSED_NAMES, f);
        }
    }

    pub(in crate::xml) fn selected(mut self, plan: &Plan) -> Ranges {
        let singles = plan.policy.dead_names.singles();
        // A range owned by dead-names stays reserved if that action was removed.
        if plan.has(rules::UNUSED_NAMES, WB) {
            self.unused.retain(|r| {
                !(contains_range(&self.regular, r) || singles && contains_range(&self.single, r))
            });
        } else {
            self.unused.clear();
        }
        if plan.has(rules::DEAD_NAMES, WB) {
            self.unused.append(&mut self.regular);
            if singles {
                self.unused.append(&mut self.single);
            }
            self.unused.sort_unstable_by_key(|r| r.start);
        }
        self.unused
    }
}

pub(in crate::xml) fn without_ranges(text: String, ranges: &[Range<usize>]) -> Result<String> {
    let mut bytes = text.into_bytes();
    let (mut read, mut written) = (0, 0);
    for range in ranges {
        ensure!(
            read <= range.start && range.start <= range.end && range.end <= bytes.len(),
            "invalid name offset"
        );
        bytes.copy_within(read..range.start, written);
        written += range.start - read;
        read = range.end;
    }
    bytes.copy_within(read.., written);
    bytes.truncate(written + bytes.len() - read);
    Ok(String::from_utf8(bytes)?)
}

fn contains_range(ranges: &[Range<usize>], item: &Range<usize>) -> bool {
    ranges
        .binary_search_by_key(&item.start, |r| r.start)
        .is_ok()
}

// Each action owns disjoint edits for the selected policy, even when
// the other action is later removed from the exported plan.
pub(crate) fn unused_finding(metrics: &Metrics, mode: DeadNames) -> Option<Finding> {
    let mut count = *metrics.get("unused_names_removed")?;
    if count == 0 {
        return None;
    }
    count -= metrics["unused_names_overlap_regular"];
    if mode.singles() {
        count -= metrics["unused_names_overlap_single"];
    }
    let rule = rules::UNUSED_NAMES;
    (count > 0).then(|| Finding {
        rule: rule.id.into(),
        scope: rule.scope,
        goals: rule.goals.into(),
        object: WB.into(),
        count,
        effect: "删除从工作簿公式和 Excel 功能字段无法追踪到的名称，包括未使用的依赖链和循环。可能删除加载项配置，影响动态引用、宏、外部调用或手工导航。".into(),
    })
}

pub(crate) fn dead_finding(metrics: &Metrics, mode: DeadNames) -> Option<Finding> {
    if metrics.get("dead_names_scanned") != Some(&1) {
        return None;
    }
    let sum = |key: &str| {
        let mut n = metrics[&format!("dead_names_{key}")];
        if mode.singles() {
            n += metrics[&format!("single_char_names_{key}")];
        }
        n
    };
    let removed =
        |suffix: &str| sum(&format!("no_match{suffix}")) + sum(&format!("text_only{suffix}"));
    let count = removed("");
    if count == 0 {
        return None;
    }
    let visible = count - removed("_hidden");
    let local = removed("_local");
    let text_only = sum("text_only");
    let compounds = sum("compound_removed");
    let rule = rules::DEAD_NAMES;
    Some(Finding {
        rule: rule.id.into(),
        scope: rule.scope,
        goals: rule.goals.into(),
        object: WB.into(),
        count,
        effect: format!(
            "移除必然报错且未发现引用或作用域冲突的名称。其中 {compounds} 个为含 #REF! 的复合表达式，{visible} 个未隐藏，{local} 个为局部名称，{text_only} 个仅命中文本。外部或后续调用可能变为 #NAME?"
        ),
    })
}
