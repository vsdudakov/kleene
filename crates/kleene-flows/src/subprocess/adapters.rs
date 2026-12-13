//! Optional per-subprocess adapters. No external command is registered implicitly.
use super::{Checked, Error, Registry, Subprocess};
use std::{collections::BTreeMap, sync::Arc};

/// An adapter decorates/replaces a named process while preserving its contract.
/// CLI implementations must validate proposed outputs through the host harness;
/// external stdout is never itself a confirmed check result.
pub trait Adapter: Send + Sync {
    fn bind(&self, local: Arc<dyn Subprocess>) -> Result<Arc<dyn Subprocess>, Error>;
}
#[derive(Default, Clone)]
pub struct Adapters {
    entries: BTreeMap<String, Arc<dyn Adapter>>,
}
impl Adapters {
    pub fn register(&mut self, name: &str, adapter: Arc<dyn Adapter>) -> Result<(), Error> {
        if name == "local" || !super::valid_name(name) || self.entries.contains_key(name) {
            return Err(Error(format!("invalid or duplicate adapter {name}")));
        }
        self.entries.insert(name.into(), adapter);
        Ok(())
    }
    pub fn route(&self, local: Registry, routes: &BTreeMap<String, String>) -> Result<Registry, Error> {
        for name in routes.keys() {
            local.get(name)?;
        }
        let mut routed = Registry::default();
        for (name, process) in local.processes {
            let chosen = routes.get(&name).map_or("local", String::as_str);
            let implementation = if chosen == "local" {
                process.clone()
            } else {
                self.entries
                    .get(chosen)
                    .ok_or_else(|| Error(format!("adapter {chosen} is not registered; {name} was not run")))?
                    .bind(process.clone())?
            };
            if implementation.name() != name || implementation.contract().schema() != process.contract().schema() {
                return Err(Error(format!("adapter {chosen} changed the contract of {name}")));
            }
            routed.register(Arc::new(Checked(implementation)))?;
        }
        Ok(routed)
    }
}
// Arc-backed implementations retain the same checked protocol as concrete ones.
impl Subprocess for Arc<dyn Subprocess> {
    fn name(&self) -> &str {
        self.as_ref().name()
    }
    fn contract(&self) -> &super::Contract {
        self.as_ref().contract()
    }
    fn run(
        &self,
        ctx: &mut super::Context<'_>,
        inputs: &crate::artifacts::Bindings,
    ) -> Result<crate::artifacts::StepResult, Error> {
        self.as_ref().run(ctx, inputs)
    }
}
