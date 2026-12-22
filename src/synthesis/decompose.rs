//! Bounded AND/OR search. A row represents a class of inputs, not a
//! sample. We may pick any observation but must solve ALL of its outcomes.
//! Opening one recursive field can replace a row by several obligations
//! even when there is no runtime choice.
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan<P, A> {
    Done(A),
    Inspect(P, Vec<Self>),
}

impl<P, A> Plan<P, A> {
    fn size(&self) -> usize {
        match self {
            Self::Done(_) => 0,
            Self::Inspect(_, arms) => 1 + arms.iter().map(Self::size).sum::<usize>(),
        }
    }
}

pub trait Problem {
    type Row: Clone + Ord;
    type Probe: Clone;
    type Action: Clone;

    fn finish(&self, rows: &[Self::Row]) -> Option<Self::Action>;
    fn probes(&self, rows: &[Self::Row]) -> Vec<Self::Probe>;
    fn refine(&self, rows: &[Self::Row], probe: &Self::Probe) -> Option<Vec<Vec<Self::Row>>>;
}

type Answer<D> = Plan<<D as Problem>::Probe, <D as Problem>::Action>;
type Cache<D> = BTreeMap<(Vec<<D as Problem>::Row>, usize), Option<Answer<D>>>;

pub fn solve<D: Problem>(domain: &D, rows: Vec<D::Row>, depth: usize) -> Result<Answer<D>, String> {
    fn go<D: Problem>(
        d: &D,
        mut rows: Vec<D::Row>,
        depth: usize,
        cache: &mut Cache<D>,
    ) -> Option<Answer<D>> {
        if rows.is_empty() {
            return None;
        }
        rows.sort_unstable();
        rows.dedup();
        let key = (rows, depth);
        if let Some(answer) = cache.get(&key) {
            return answer.clone();
        }
        let rows = &key.0;
        let answer = if let Some(action) = d.finish(rows) {
            Some(Plan::Done(action))
        } else if depth == 0 {
            None
        } else {
            d.probes(rows)
                .into_iter()
                .filter_map(|probe| {
                    let parts = d.refine(rows, &probe)?;
                    if parts.is_empty() {
                        return None;
                    }
                    let arms = parts
                        .into_iter()
                        .map(|part| go(d, part, depth - 1, cache))
                        .collect::<Option<Vec<_>>>()?;
                    Some(Plan::Inspect(probe, arms))
                })
                .min_by_key(Plan::size)
        };
        cache.insert(key, answer.clone());
        answer
    }

    go(domain, rows, depth, &mut BTreeMap::new())
        .ok_or_else(|| format!("no total decomposition within depth {depth}"))
}
