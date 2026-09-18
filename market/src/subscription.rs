//! Bounded lifecycle for the detailed option roots selected by the daily mover roster.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const MAXIMUM_OPTION_ROOTS: usize = 20;
pub const MAXIMUM_CONTRACTS_PER_ROOT: usize = 12;
pub const MAXIMUM_OPTION_STREAM_SYMBOLS: usize = MAXIMUM_OPTION_ROOTS * MAXIMUM_CONTRACTS_PER_ROOT;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OptionRootState {
    DiscoveryOnly,
    Hydrating,
    OptionActive,
    PinnedPosition,
    Releasing,
    Unsubscribed,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct OptionSubscriptionDelta {
    pub underlying_symbol: String,
    pub generation: u64,
    pub add: Vec<String>,
    pub remove: Vec<String>,
    pub state: OptionRootState,
    pub reason: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct OptionRootSubscription {
    pub underlying_symbol: String,
    pub state: OptionRootState,
    pub pinned_by_position: bool,
    pub release_requested: bool,
    pub contracts: Vec<String>,
    pub generation: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SubscriptionOutcome {
    NoChange,
    HydrationRequired { symbol: String },
    Delta(OptionSubscriptionDelta),
    HeldByPosition { symbol: String },
}

pub struct OptionSubscriptionManager {
    maximum_roots: usize,
    maximum_contracts_per_root: usize,
    roots: BTreeMap<String, OptionRootSubscription>,
    next_generation: u64,
}

impl Default for OptionSubscriptionManager {
    fn default() -> Self {
        Self::new(MAXIMUM_OPTION_ROOTS, MAXIMUM_CONTRACTS_PER_ROOT)
            .expect("static subscription limits are valid")
    }
}

impl OptionSubscriptionManager {
    /// Creates a manager with explicit capacity reservations.
    ///
    /// # Errors
    ///
    /// Rejects zero or system-wide bounds larger than the qualified `DXLink` capacity.
    pub fn new(
        maximum_roots: usize,
        maximum_contracts_per_root: usize,
    ) -> Result<Self, SubscriptionError> {
        if maximum_roots == 0
            || maximum_roots > MAXIMUM_OPTION_ROOTS
            || maximum_contracts_per_root == 0
            || maximum_contracts_per_root > MAXIMUM_CONTRACTS_PER_ROOT
        {
            return Err(SubscriptionError::InvalidCapacity);
        }
        Ok(Self {
            maximum_roots,
            maximum_contracts_per_root,
            roots: BTreeMap::new(),
            next_generation: 1,
        })
    }

    /// Reserves a detailed root and requests point-in-time chain hydration.
    ///
    /// # Errors
    ///
    /// Fails closed when the root identity is invalid or all detailed slots are occupied.
    pub fn admit(&mut self, symbol: &str) -> Result<SubscriptionOutcome, SubscriptionError> {
        let symbol = normalize_symbol(symbol)?;
        if self.roots.get(&symbol).is_some_and(|root| {
            !matches!(
                root.state,
                OptionRootState::DiscoveryOnly | OptionRootState::Unsubscribed
            )
        }) {
            return Ok(SubscriptionOutcome::NoChange);
        }
        if self.occupied_roots() >= self.maximum_roots {
            return Err(SubscriptionError::RootCapacityExhausted);
        }
        let generation = self.generation();
        self.roots.insert(
            symbol.clone(),
            OptionRootSubscription {
                underlying_symbol: symbol.clone(),
                state: OptionRootState::Hydrating,
                pinned_by_position: false,
                release_requested: false,
                contracts: Vec::new(),
                generation,
            },
        );
        Ok(SubscriptionOutcome::HydrationRequired { symbol })
    }

    /// Activates or refreshes one root from a broker-selected bounded chain.
    ///
    /// # Errors
    ///
    /// Rejects unknown/unreserved roots, malformed or duplicate contracts, and per-root overflow.
    pub fn activate(
        &mut self,
        symbol: &str,
        contracts: Vec<String>,
    ) -> Result<SubscriptionOutcome, SubscriptionError> {
        let symbol = normalize_symbol(symbol)?;
        let normalized = normalize_contracts(contracts, self.maximum_contracts_per_root)?;
        let prior = self
            .roots
            .get(&symbol)
            .ok_or(SubscriptionError::RootNotAdmitted)?;
        if matches!(
            prior.state,
            OptionRootState::DiscoveryOnly | OptionRootState::Unsubscribed
        ) {
            return Err(SubscriptionError::RootNotAdmitted);
        }
        let old = prior.contracts.iter().cloned().collect::<BTreeSet<_>>();
        let next = normalized.iter().cloned().collect::<BTreeSet<_>>();
        let add = next.difference(&old).cloned().collect::<Vec<_>>();
        let remove = old.difference(&next).cloned().collect::<Vec<_>>();
        let generation = self.generation();
        let root = self
            .roots
            .get_mut(&symbol)
            .ok_or(SubscriptionError::RootNotAdmitted)?;
        root.contracts = normalized;
        root.state = if root.pinned_by_position {
            OptionRootState::PinnedPosition
        } else {
            OptionRootState::OptionActive
        };
        root.generation = generation;
        if add.is_empty() && remove.is_empty() {
            return Ok(SubscriptionOutcome::NoChange);
        }
        Ok(SubscriptionOutcome::Delta(OptionSubscriptionDelta {
            underlying_symbol: symbol,
            generation,
            add,
            remove,
            state: root.state,
            reason: "CHAIN_HYDRATED_OR_REFRESHED".to_owned(),
        }))
    }

    /// Requests release. Position pins always win and defer removal.
    ///
    /// # Errors
    ///
    /// Rejects malformed symbols.
    pub fn release(&mut self, symbol: &str) -> Result<SubscriptionOutcome, SubscriptionError> {
        let symbol = normalize_symbol(symbol)?;
        let Some(existing) = self.roots.get(&symbol) else {
            return Ok(SubscriptionOutcome::NoChange);
        };
        if existing.pinned_by_position {
            let Some(root) = self.roots.get_mut(&symbol) else {
                return Ok(SubscriptionOutcome::NoChange);
            };
            root.release_requested = true;
            root.state = OptionRootState::PinnedPosition;
            return Ok(SubscriptionOutcome::HeldByPosition { symbol });
        }
        let generation = self.generation();
        let Some(root) = self.roots.get_mut(&symbol) else {
            return Ok(SubscriptionOutcome::NoChange);
        };
        let remove = std::mem::take(&mut root.contracts);
        root.release_requested = false;
        root.state = OptionRootState::Unsubscribed;
        root.generation = generation;
        if remove.is_empty() {
            return Ok(SubscriptionOutcome::NoChange);
        }
        Ok(SubscriptionOutcome::Delta(OptionSubscriptionDelta {
            underlying_symbol: symbol,
            generation,
            add: Vec::new(),
            remove,
            state: OptionRootState::Unsubscribed,
            reason: "MOVER_RELEASED".to_owned(),
        }))
    }

    /// Pins a root for position safety, reserving/hydrating it if necessary.
    ///
    /// # Errors
    ///
    /// Fails when a new pin cannot reserve bounded capacity.
    pub fn pin(&mut self, symbol: &str) -> Result<SubscriptionOutcome, SubscriptionError> {
        let symbol = normalize_symbol(symbol)?;
        if !self.roots.contains_key(&symbol)
            || self.roots[&symbol].state == OptionRootState::Unsubscribed
        {
            let outcome = self.admit(&symbol)?;
            let root = self
                .roots
                .get_mut(&symbol)
                .ok_or(SubscriptionError::RootNotAdmitted)?;
            root.pinned_by_position = true;
            return Ok(outcome);
        }
        let root = self
            .roots
            .get_mut(&symbol)
            .ok_or(SubscriptionError::RootNotAdmitted)?;
        root.pinned_by_position = true;
        if !root.contracts.is_empty() {
            root.state = OptionRootState::PinnedPosition;
        }
        Ok(SubscriptionOutcome::NoChange)
    }

    /// Removes a position pin and completes a deferred release when required.
    ///
    /// # Errors
    ///
    /// Rejects malformed symbols.
    pub fn unpin(&mut self, symbol: &str) -> Result<SubscriptionOutcome, SubscriptionError> {
        let symbol = normalize_symbol(symbol)?;
        let Some(root) = self.roots.get_mut(&symbol) else {
            return Ok(SubscriptionOutcome::NoChange);
        };
        root.pinned_by_position = false;
        if root.release_requested {
            return self.release(&symbol);
        }
        if !root.contracts.is_empty() {
            root.state = OptionRootState::OptionActive;
        }
        Ok(SubscriptionOutcome::NoChange)
    }

    #[must_use]
    pub fn roots(&self) -> Vec<OptionRootSubscription> {
        self.roots.values().cloned().collect()
    }

    #[must_use]
    pub fn active_contract_count(&self) -> usize {
        self.roots.values().map(|root| root.contracts.len()).sum()
    }

    fn occupied_roots(&self) -> usize {
        self.roots
            .values()
            .filter(|root| {
                !matches!(
                    root.state,
                    OptionRootState::DiscoveryOnly | OptionRootState::Unsubscribed
                )
            })
            .count()
    }

    fn generation(&mut self) -> u64 {
        let value = self.next_generation;
        self.next_generation = self.next_generation.saturating_add(1);
        value
    }
}

fn normalize_symbol(value: &str) -> Result<String, SubscriptionError> {
    let symbol = value.trim().to_ascii_uppercase();
    if symbol.is_empty()
        || symbol.len() > 16
        || !symbol
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'/' | b'-'))
    {
        return Err(SubscriptionError::InvalidSymbol);
    }
    Ok(symbol)
}

fn normalize_contracts(
    contracts: Vec<String>,
    maximum: usize,
) -> Result<Vec<String>, SubscriptionError> {
    if contracts.len() < 2 || contracts.len() > maximum {
        return Err(SubscriptionError::InvalidContractPopulation);
    }
    let normalized = contracts
        .into_iter()
        .map(|value| value.trim().to_owned())
        .collect::<Vec<_>>();
    let unique = normalized.iter().collect::<BTreeSet<_>>();
    if normalized.iter().any(String::is_empty) || unique.len() != normalized.len() {
        return Err(SubscriptionError::InvalidContractPopulation);
    }
    Ok(normalized)
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum SubscriptionError {
    #[error("option subscription capacity is outside the qualified bounds")]
    InvalidCapacity,
    #[error("underlying symbol is invalid")]
    InvalidSymbol,
    #[error("all detailed option-root slots are occupied")]
    RootCapacityExhausted,
    #[error("option root must be admitted before chain activation")]
    RootNotAdmitted,
    #[error("selected option contracts are empty, duplicated, or over capacity")]
    InvalidContractPopulation,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contracts(symbol: &str) -> Vec<String> {
        vec![format!(".{symbol}-C100"), format!(".{symbol}-P100")]
    }

    #[test]
    fn admission_requires_hydration_then_emits_only_the_contract_delta() {
        let mut manager = OptionSubscriptionManager::default();
        assert_eq!(
            manager.admit("amd").unwrap(),
            SubscriptionOutcome::HydrationRequired {
                symbol: "AMD".to_owned()
            }
        );
        let SubscriptionOutcome::Delta(delta) = manager.activate("AMD", contracts("AMD")).unwrap()
        else {
            panic!("activation did not emit a delta")
        };
        assert_eq!(delta.add.len(), 2);
        assert!(delta.remove.is_empty());
        assert_eq!(delta.state, OptionRootState::OptionActive);
        assert_eq!(manager.active_contract_count(), 2);
    }

    #[test]
    fn position_pin_defers_release_until_unpinned() {
        let mut manager = OptionSubscriptionManager::default();
        manager.admit("AMD").unwrap();
        manager.activate("AMD", contracts("AMD")).unwrap();
        manager.pin("AMD").unwrap();
        assert_eq!(
            manager.release("AMD").unwrap(),
            SubscriptionOutcome::HeldByPosition {
                symbol: "AMD".to_owned()
            }
        );
        let SubscriptionOutcome::Delta(delta) = manager.unpin("AMD").unwrap() else {
            panic!("deferred release did not remove subscriptions")
        };
        assert_eq!(delta.remove.len(), 2);
        assert_eq!(delta.state, OptionRootState::Unsubscribed);
    }

    #[test]
    fn chain_refresh_is_a_minimal_add_remove_delta() {
        let mut manager = OptionSubscriptionManager::default();
        manager.admit("AMD").unwrap();
        manager.activate("AMD", contracts("AMD")).unwrap();
        let SubscriptionOutcome::Delta(delta) = manager
            .activate("AMD", vec![".AMD-C100".to_owned(), ".AMD-P105".to_owned()])
            .unwrap()
        else {
            panic!("refresh did not emit a delta")
        };
        assert_eq!(delta.add, vec![".AMD-P105"]);
        assert_eq!(delta.remove, vec![".AMD-P100"]);
    }

    #[test]
    fn manager_enforces_root_and_contract_bounds() {
        let mut manager = OptionSubscriptionManager::new(1, 2).unwrap();
        manager.admit("AMD").unwrap();
        assert_eq!(
            manager.admit("NVDA"),
            Err(SubscriptionError::RootCapacityExhausted)
        );
        assert_eq!(
            manager.activate("AMD", vec!["ONE".to_owned()]),
            Err(SubscriptionError::InvalidContractPopulation)
        );
    }
}
