//! Host consumer vocabulary for heterogeneous bounded producer counters.
//! A lower bound of zero is not an exact zero. Do not sum overlapping scopes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loss { Exact(u64), AtLeast(u64), Unknown }

impl Loss {
    /// A declared producer maximum is part of the trusted adapter contract.
    /// Legacy max values do not distinguish exact max from overflow.
    pub fn legacy(count: u64, maximum: u64) -> Option<Self> {
        if maximum == 0 || count > maximum { return None; }
        Some(if count == maximum { Self::AtLeast(count) } else { Self::Exact(count) })
    }

    pub fn typed(count: u64, lower_bound: bool, maximum: u64) -> Option<Self> {
        if maximum == 0 || count > maximum || (lower_bound && count != maximum) { return None; }
        Some(if lower_bound { Self::AtLeast(count) } else { Self::Exact(count) })
    }

    /// Only for independently established disjoint, compatible evidence windows.
    /// Unknown is not zero. Overflow cannot produce a false exact count.
    pub fn combine_disjoint(self, other: Self) -> Self {
        let (a, b, exact) = match (self, other) {
            (Self::Exact(a), Self::Exact(b)) => (a,b,true),
            (Self::AtLeast(a), Self::Exact(b)) |
            (Self::Exact(a), Self::AtLeast(b)) |
            (Self::AtLeast(a), Self::AtLeast(b)) => (a,b,false),
            _ => return Self::Unknown,
        };
        match a.checked_add(b) {
            Some(n) if exact => Self::Exact(n),
            Some(n) => Self::AtLeast(n),
            None => Self::AtLeast(u64::MAX),
        }
    }

    /// Use decimal strings at the QML/JS boundary to avoid rounding u64.
    pub fn wire(self) -> serde_json::Value {
        match self {
            Self::Exact(n) => serde_json::json!({"kind":"exact","count":n.to_string()}),
            Self::AtLeast(n) => serde_json::json!({"kind":"at_least","count":n.to_string()}),
            Self::Unknown => serde_json::json!({"kind":"unknown"}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn producer_widths_are_not_evidence_of_completeness() {
        for max in [i32::MAX as u64, (1u64 << 53)-1, u64::MAX] {
            assert_eq!(Loss::legacy(max-1,max),Some(Loss::Exact(max-1)));
            assert_eq!(Loss::legacy(max,max),Some(Loss::AtLeast(max)));
            assert_eq!(Loss::typed(max,false,max),Some(Loss::Exact(max)));
            assert_eq!(Loss::typed(max,true,max),Some(Loss::AtLeast(max)));
            assert_eq!(Loss::typed(max-1,true,max),None);
        }
        assert_eq!(Loss::Exact(u64::MAX).wire()["count"],"18446744073709551615");
        assert_eq!(Loss::Exact(u64::MAX).combine_disjoint(Loss::Exact(1)), Loss::AtLeast(u64::MAX));
        assert_eq!(Loss::Unknown.combine_disjoint(Loss::Exact(0)),Loss::Unknown);
    }
    #[test]
    fn bounded_loss_aggregation_reference() {
        for a in 0..=8 {
            for b in 0..=8 {
                for a_exact in [true,false] {
                    for b_exact in [true,false] {
                        let left = if a_exact { Loss::Exact(a) } else { Loss::AtLeast(a) };
                        let right = if b_exact { Loss::Exact(b) } else { Loss::AtLeast(b) };
                        let out = left.combine_disjoint(right);
                        assert_eq!(out, right.combine_disjoint(left));
                        for x in a..=if a_exact {a} else {12} {
                            for y in b..=if b_exact {b} else {12} {
                                match out {
                                    Loss::Exact(n) => assert_eq!(n,x+y),
                                    Loss::AtLeast(n) => assert!(n<=x+y),
                                    Loss::Unknown => panic!("known inputs lost"),
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
