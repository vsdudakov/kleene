//! The registry: one list of tools from every provider, a set offered to the
//! model, permissions, and routing a call to its provider.

use super::{CallContext, Outcome, ToolProvider, ToolSpec};
use crate::model::ToolCall;
use crate::workspace::paths::glob_match;
use serde_json::Value;

/// Whether a call may run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Admission {
    Allow,
    /// Refused, with what the model is told.
    Refuse(String),
}

/// Decides each call before it runs: the mode, a person's yes or no.
pub trait Gate {
    fn admit(&mut self, spec: &ToolSpec, title: &str, args: &Value) -> Admission;
}

pub struct ToolRegistry {
    providers: Vec<Box<dyn ToolProvider>>,
    specs: Vec<ToolSpec>,
}

impl ToolRegistry {
    pub fn new(providers: Vec<Box<dyn ToolProvider>>) -> ToolRegistry {
        let specs: Vec<ToolSpec> = providers.iter().flat_map(|p| p.specs()).collect();
        ToolRegistry { providers, specs }
    }

    pub fn names(&self) -> Vec<String> {
        self.specs.iter().map(|s| s.name.clone()).collect()
    }

    /// The request's `tools` for the `offered` names. The list is part of the
    /// cached prefix: a flow's model states that share a conversation should
    /// offer the same names.
    pub fn schemas(&self, offered: &[String]) -> Value {
        let mut out = Vec::new();
        for o in offered {
            if o.contains('*') {
                out.extend(self.specs.iter().filter(|s| glob_match(o, &s.name)).map(ToolSpec::schema));
            } else if let Some(s) = self.find(o) {
                out.push(s.schema());
            }
        }
        Value::Array(out)
    }

    pub fn find(&self, name: &str) -> Option<&ToolSpec> {
        self.specs.iter().find(|s| s.name == name)
    }

    /// The person's title of a call: `Read(src/a.rs)`.
    pub fn title(&self, call: &ToolCall) -> String {
        self.find(&call.name).map_or_else(|| call.name.clone(), |s| s.title(&call.args()))
    }

    /// Runs a call through the gate and its provider; a tool outside
    /// `offered` is refused.
    pub fn call(
        &mut self,
        call: &ToolCall,
        offered: &[String],
        gate: &mut dyn Gate,
        context: &mut CallContext,
    ) -> Outcome {
        let args = call.args();
        let offers = |name: &str| offered.iter().any(|o| o == name || (o.contains('*') && glob_match(o, name)));
        let Some(spec) = self.find(&call.name).filter(|s| offers(&s.name)).cloned() else {
            return Outcome::refused(format!("No tool `{}` here. Tools: {}.", call.name, offered.join(", ")));
        };
        let args = match self.providers.iter().find_map(|p| p.prepare(&spec.name, &args)) {
            Some(Ok(prepared)) => prepared,
            Some(Err(why)) => return Outcome::failed(why),
            None => args,
        };
        if let Admission::Refuse(why) = gate.admit(&spec, &spec.title(&args), &spec.permission_args(&args)) {
            return Outcome::refused(why);
        }
        let outcome = self
            .providers
            .iter_mut()
            .find_map(|p| p.call(&spec.name, &args, context))
            .unwrap_or_else(|| Outcome::failed(format!("No provider answers `{}`.", spec.name)));
        // (A search of deferred tools started their server: its tools are the registry's from now on.)
        if spec.name == crate::mcp::TOOL_SEARCH {
            self.specs = self.providers.iter().flat_map(|p| p.specs()).collect();
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interrupt::Interrupt;
    use crate::tools::{Effect, ToolView};
    use serde_json::json;

    struct Echo;

    impl ToolProvider for Echo {
        fn specs(&self) -> Vec<ToolSpec> {
            ["echo", "rm"]
                .iter()
                .map(|n| ToolSpec {
                    name: (*n).into(),
                    label: "Echo".into(),
                    description: String::new(),
                    parameters: json!({}),
                    effect: if *n == "rm" { Effect::Change } else { Effect::Observe },
                    subject: Some("text".into()),
                })
                .collect()
        }

        fn call(&mut self, name: &str, args: &Value, _: &mut CallContext) -> Option<Outcome> {
            Some(Outcome::done(format!("{name}:{}", args["text"]), ToolView::Summary(String::new())))
        }
    }

    struct NoChanges;

    impl Gate for NoChanges {
        fn admit(&mut self, spec: &ToolSpec, _: &str, _: &Value) -> Admission {
            if spec.effect == Effect::Observe { Admission::Allow } else { Admission::Refuse("plan mode".into()) }
        }
    }

    fn call(name: &str) -> ToolCall {
        ToolCall { id: "1".into(), name: name.into(), arguments: r#"{"text":"hi"}"#.into() }
    }

    #[test]
    fn routes_offers_and_gates() {
        let mut registry = ToolRegistry::new(vec![Box::new(Echo)]);
        let all = registry.names();
        let mut cx = CallContext::new(Interrupt::default());
        assert_eq!(registry.call(&call("echo"), &all, &mut NoChanges, &mut cx).for_model, "echo:\"hi\"");
        assert_eq!(registry.call(&call("rm"), &all, &mut NoChanges, &mut cx).for_model, "plan mode");
        assert_eq!(registry.title(&call("echo")), "Echo(hi)");
        let narrow = vec!["echo".to_string()];
        assert_eq!(registry.schemas(&narrow).as_array().unwrap().len(), 1);
        assert!(!registry.call(&call("rm"), &narrow, &mut NoChanges, &mut cx).ok);
    }
    #[test]
    fn permission_checks_the_prepared_operation_before_a_provider_can_execute_it() {
        struct Prepared;
        impl ToolProvider for Prepared {
            fn specs(&self) -> Vec<ToolSpec> {
                vec![ToolSpec {
                    name: "probe".into(),
                    label: "Probe".into(),
                    description: String::new(),
                    parameters: json!({}),
                    effect: Effect::Execute,
                    subject: Some("command".into()),
                }]
            }
            fn prepare(&self, _: &str, _: &Value) -> Option<Result<Value, String>> {
                Some(Ok(json!({"program":"rustc", "args":["--version"]})))
            }
            fn call(&mut self, _: &str, _: &Value, _: &mut CallContext) -> Option<Outcome> {
                panic!("denied operation must not run")
            }
        }
        struct DenyPrepared;
        impl Gate for DenyPrepared {
            fn admit(&mut self, _: &ToolSpec, title: &str, args: &Value) -> Admission {
                assert_eq!(args["command"], "rustc --version");
                assert_eq!(title, "Probe(rustc --version)");
                Admission::Refuse("denied".into())
            }
        }
        let mut tools = ToolRegistry::new(vec![Box::new(Prepared)]);
        let mut context = CallContext::new(Interrupt::default());
        assert!(tools.call(&call("probe"), &["probe".into()], &mut DenyPrepared, &mut context).refused);
    }
}
