use std::collections::HashMap;
use std::time::Instant;

use super::{paths, read};

type Engine = (u64, u64);
type Clients = HashMap<u64, HashMap<String, Engine>>;

pub(super) struct Sampler {
    pci: String,
    previous: Option<(Instant, Clients)>,
}

impl Sampler {
    pub(super) fn new(pci: &str) -> Self {
        Self {
            pci: pci.into(),
            previous: None,
        }
    }

    pub(super) fn sample(&mut self) -> Option<f64> {
        let mut clients = Clients::new();
        for process in paths("/proc").filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|id| id.bytes().all(|byte| byte.is_ascii_digit()))
        }) {
            for fd in paths(process.join("fdinfo")) {
                if let Some((id, engines)) = parse(&read(fd), &self.pci) {
                    let client = clients.entry(id).or_default();
                    for (name, engine) in engines {
                        // A client may be shared by multiple descriptors or processes.
                        let old = client.entry(name).or_insert(engine);
                        if engine.0 > old.0 {
                            *old = engine;
                        }
                    }
                }
            }
        }
        let (start, before) = self.previous.replace((Instant::now(), clients))?;
        let (end, after) = self.previous.as_ref()?;
        estimate(&before, after, (*end - start).as_secs_f64() * 1e9)
    }
}

fn parse(text: &str, pci: &str) -> Option<(u64, HashMap<String, Engine>)> {
    let field = |key: &str| {
        text.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            (name == key).then(|| value.trim())
        })
    };
    if field("drm-driver")? != "i915" || field("drm-pdev")? != pci {
        return None;
    }
    let id = field("drm-client-id")?.parse().ok()?;
    let engines: HashMap<_, _> = text
        .lines()
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            let name = name.strip_prefix("drm-engine-")?;
            let time = value.trim().strip_suffix(" ns")?.parse().ok()?;
            let capacity = field(&format!("drm-engine-capacity-{name}"))
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(1)
                .max(1);
            Some((name.to_owned(), (time, capacity)))
        })
        .collect();
    (!engines.is_empty()).then_some((id, engines))
}

fn estimate(before: &Clients, after: &Clients, elapsed_ns: f64) -> Option<f64> {
    let mut totals = HashMap::<&str, (u64, u64)>::new();
    for (id, engines) in after {
        let Some(previous) = before.get(id) else {
            continue;
        };
        for (name, &(current, capacity)) in engines {
            if let Some(&(old, _)) = previous.get(name)
                && let Some(delta) = current.checked_sub(old)
            {
                let total = totals.entry(name).or_insert((0, capacity));
                total.0 = total.0.saturating_add(delta);
                total.1 = total.1.max(capacity);
            }
        }
    }
    totals
        .into_values()
        .filter_map(|(busy, capacity)| crate::percent(busy as f64, elapsed_ns * capacity as f64))
        .reduce(f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimates_only_matching_clients_and_accounts_for_engine_capacity() {
        let a = "drm-driver:\ti915\ndrm-pdev:\t0000:00:02.0\ndrm-client-id:\t42\n\
                 drm-engine-render:\t20 ns\ndrm-engine-capacity-render:\t2\n";
        let b = a.replace("20 ns", "100 ns");
        assert!(parse(a, "0000:01:00.0").is_none());
        let before = [parse(a, "0000:00:02.0").unwrap()].into();
        let after = [parse(&b, "0000:00:02.0").unwrap()].into();
        assert_eq!(estimate(&before, &after, 100.0), Some(40.0));
        assert_eq!(estimate(&Clients::new(), &after, 100.0), None);
    }
}
