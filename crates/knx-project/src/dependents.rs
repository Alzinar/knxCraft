//! Works out which other settings change along with one that the user changes.
//!
//! Products describe this in two ways. An `Assign` in the page tree copies a
//! value while its part of the tree is visible. A `ParameterCalculation` is a
//! piece of JavaScript that works in both directions between two groups of
//! settings. ETS stores the results like values of the user.

use std::collections::{HashMap, HashSet};

use crate::Error;
use crate::program::{ModuleInstance, Program, Stored, Visible, collect, same_value};
use crate::script::{self, Value};
use crate::values::ValueType;
use crate::xml::Element;

/// Results can lead to more results. Real products need two or three rounds.
const MAX_ROUNDS: usize = 20;

/// One calculation of the program, or of a module that is in use.
struct Calculation<'a> {
    element: &'a Element,
    /// Name in the script and ID in the device.
    left: Vec<(&'a str, String)>,
    right: Vec<(&'a str, String)>,
}

impl Program<'_> {
    /// The settings that have to be stored if `value` is stored for `id`, with
    /// that one first.
    pub fn with_dependents(
        &self,
        stored: &Stored,
        id: &str,
        value: &str,
    ) -> Result<Vec<(String, String)>, Error> {
        let mut state = stored.clone();
        let mut visible = self.evaluate(&state)?;
        state.values.insert(id.to_owned(), value.to_owned());
        let mut order = vec![id.to_owned()];
        let mut changed = vec![id.to_owned()];
        let mut calculated = HashSet::new();
        for _ in 0..MAX_ROUNDS {
            for (id, value) in self.calculate(&state, &visible, &changed, &mut calculated)? {
                state.values.insert(id.clone(), value);
                changed.push(id);
            }
            let now = self.evaluate(&state)?;
            order.append(&mut changed);
            // An assignment counts when it becomes visible or gets another
            // value. Otherwise the user may have changed its result since.
            for (target, value) in &now.assignments {
                let is_old = visible
                    .assignments
                    .iter()
                    .any(|(t, v)| t == target && same_value(v, value));
                let current = self.value_of(&state, &visible, target);
                if !is_old && !current.is_some_and(|current| same_value(&current, value)) {
                    state.values.insert(target.clone(), value.clone());
                    changed.push(target.clone());
                }
            }
            visible = now;
            if changed.is_empty() {
                let mut seen = HashSet::new();
                order.retain(|id| seen.insert(id.clone()));
                let value = |id: String| state.values.get(&id).cloned().map(|value| (id, value));
                return Ok(order.into_iter().filter_map(value).collect());
            }
        }
        Err(Error::ProductTooComplex(self.id().to_owned()))
    }

    fn value_of(&self, stored: &Stored, visible: &Visible, id: &str) -> Option<String> {
        let own = stored.values.get(id).or_else(|| visible.assigned.get(id));
        own.cloned().or_else(|| self.default_of(id))
    }

    /// The results of all calculations with one of the changed settings.
    fn calculate(
        &self,
        stored: &Stored,
        visible: &Visible,
        changed: &[String],
        calculated: &mut HashSet<(String, String)>,
    ) -> Result<Vec<(String, String)>, Error> {
        let mut results: Vec<(String, String)> = Vec::new();
        for calculation in self.calculations(&visible.modules) {
            let has = |side: &[(&str, String)]| side.iter().any(|(_, id)| changed.contains(id));
            let (transformation, targets) = if has(&calculation.left) {
                ("LRTransformation", &calculation.right)
            } else if has(&calculation.right) {
                ("RLTransformation", &calculation.left)
            } else {
                continue;
            };
            let id = calculation.element.attribute("Id").unwrap_or_default();
            // The own results must not start it again in the other direction.
            let first = calculation.left.first().or(calculation.right.first());
            let instance = first.map(|(_, id)| id.clone()).unwrap_or_default();
            if !calculated.insert((id.to_owned(), instance)) {
                continue;
            }
            // Newer products can name a function of a script instead.
            let function = format!("{transformation}Func");
            let mut others = calculation.element.attributes();
            if others.any(|(name, value)| name == function && !value.is_empty()) {
                return Err(self.not_calculated(id));
            }
            let code = calculation.element.elements();
            let code: String = code
                .filter(|e| e.name == transformation)
                .map(Element::text)
                .collect();
            if code.trim().is_empty() {
                continue;
            }
            let variables: Vec<_> = calculation
                .left
                .iter()
                .chain(&calculation.right)
                .map(|(name, id)| {
                    let value = self.value_of(stored, visible, id).unwrap_or_default();
                    (*name, value, self.type_of(id))
                })
                .collect();
            let names: Vec<_> = targets.iter().map(|(name, _)| *name).collect();
            let values = run(&code, &variables, &names).ok_or_else(|| self.not_calculated(id))?;
            for ((name, target), value) in targets.iter().zip(values) {
                let before = variables.iter().find(|(n, ..)| n == name);
                let (_, before, value_type) = before.expect("all names are variables");
                if same_value(before, &value) {
                    continue;
                }
                // How ETS rounds has not been checked, so nothing is rounded.
                if value_type.is_none_or(|value_type| !value_type.allows(&value)) {
                    return Err(self.not_calculated(id));
                }
                results.push((target.clone(), value));
            }
        }
        Ok(results)
    }

    fn not_calculated(&self, id: &str) -> Error {
        Error::NotCalculated(self.short(id).to_owned())
    }

    fn calculations(&self, modules: &[ModuleInstance]) -> Vec<Calculation<'_>> {
        let mut found = Vec::new();
        let mut containers = vec![(self.root(), None)];
        for module in modules {
            let definition = self.get(&module.definition);
            containers.extend(definition.map(|definition| (definition, Some(module))));
        }
        for (container, module) in containers {
            let statics = container.elements().filter(|e| e.name == "Static");
            let mut elements = Vec::new();
            for part in statics {
                collect(part, "ParameterCalculation", &mut elements);
            }
            for element in elements {
                let side = |name: &str| -> Vec<(&str, String)> {
                    element
                        .elements()
                        .filter(|e| e.name == name)
                        .flat_map(Element::elements)
                        .filter_map(|e| {
                            let id = self.short(e.attribute("RefId")?);
                            let id = match module {
                                Some(module) => module.key(id),
                                None => id.to_owned(),
                            };
                            Some((e.attribute("AliasName")?, id))
                        })
                        .collect()
                };
                found.push(Calculation {
                    element,
                    left: side("LParameters"),
                    right: side("RParameters"),
                });
            }
        }
        found
    }

    fn type_of(&self, id: &str) -> Option<&ValueType> {
        self.value_type(self.reference(id)?.1).map(AsRef::as_ref)
    }

    fn default_of(&self, id: &str) -> Option<String> {
        let (reference, base) = self.reference(id)?;
        let value = reference.attribute("Value").or(base.attribute("Value"));
        value.map(str::to_owned)
    }
}

impl ModuleInstance {
    /// ID in the device of an element of the module definition.
    fn key(&self, id: &str) -> String {
        match id.strip_prefix(&self.definition) {
            Some(rest) if rest.starts_with('_') => format!("{}{rest}", self.instance),
            _ => id.to_owned(),
        }
    }
}

/// Runs a script and returns what the variables `names` hold afterwards. `None`
/// if it fails or a result is not a finite number or a text.
fn run(
    code: &str,
    variables: &[(&str, String, Option<&ValueType>)],
    names: &[&str],
) -> Option<Vec<String>> {
    let variables = variables.iter().map(|(name, value, value_type)| {
        let is_text = matches!(value_type, Some(ValueType::Text { .. }));
        let value = match value.parse() {
            Ok(number) if !is_text => Value::Number(number),
            _ => Value::Text(value.clone()),
        };
        ((*name).to_owned(), value)
    });
    let mut variables: HashMap<_, _> = variables.collect();
    script::run(code, &mut variables)?;
    let results = names.iter().map(|name| match variables.get(*name)? {
        Value::Bool(is_true) => Some(u8::from(*is_true).to_string()),
        value => script::to_text(value),
    });
    results.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_are_stored_values() {
        let calculate = |code: &str| {
            let variables = [("a", "5".to_owned(), None), ("b", "2.5E1".to_owned(), None)];
            run(code, &variables, &["a", "b"])
        };
        let strings = |a: &str, b: &str| Some(vec![a.to_owned(), b.to_owned()]);
        assert_eq!(calculate("b"), strings("5", "25"));
        assert_eq!(calculate("b = a / 2; a = b > 2"), strings("1", "2.5"));
        assert_eq!(calculate("b = a / 0"), None);
        assert_eq!(calculate("b = "), None);
    }
}
