//! 按最新磁盘顺序重排应用，保留本次 Shell 未返回的记录。
use super::{storage_result, Apps};

pub(super) type AppOrder = std::collections::BTreeMap<String, usize>;

pub(super) fn app_order(value: Option<serde_json::Value>) -> std::io::Result<AppOrder> {
    Ok(value.map(serde_json::from_value).transpose()?.unwrap_or_default())
}

impl Apps {
    pub(super) fn reordered(&self, mut previous: AppOrder, from: usize, to: usize) -> std::io::Result<AppOrder> {
        let mut order: Vec<_> = (0..self.apps.len()).collect();
        order.sort_by_cached_key(|&i| previous.get(&self.apps[i].spec).copied().unwrap_or(usize::MAX));
        let (Some(a), Some(b)) = (order.iter().position(|i| *i == from), order.iter().position(|i| *i == to)) else {
            return Err(std::io::ErrorKind::InvalidInput.into());
        };
        order.remove(a);
        order.insert(b, from);

        // Shell 枚举可能暂时缺少应用。只重排本次可见目录，保留其他记录和原槽位。
        for app in &self.apps {
            previous.remove(&app.spec);
        }
        let reserved: std::collections::HashSet<_> = previous.values().copied().collect();
        for (pos, i) in (0..).filter(|p| !reserved.contains(p)).zip(order) {
            previous.insert(self.apps[i].spec.clone(), pos);
        }
        Ok(previous)
    }

    pub(super) fn arrange(&mut self, from: usize, to: usize) {
        let mut saved = None;
        let result = crate::config::LauncherMap::Order.update(|disk| {
            let order = self.reordered(app_order(disk.cloned())?, from, to)?;
            let value = serde_json::to_value(&order)?;
            saved = Some(order);
            Ok(value)
        });
        if let Some(order) = storage_result("save order", result).and(saved) {
            self.order = order;
            self.filter();
        }
    }
}
