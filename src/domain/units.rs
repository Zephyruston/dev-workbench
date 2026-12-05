use std::collections::BTreeMap;

pub type Unit = String;
pub type Amount = i64;
pub type Balance = BTreeMap<Unit, Amount>;

pub fn add(balance: &mut Balance, unit: &str, amount: Amount) {
    *balance.entry(unit.to_string()).or_insert(0) += amount;
}

pub fn amount_for(balance: &Balance, unit: &str) -> Amount {
    balance.get(unit).copied().unwrap_or(0)
}

pub fn format_amount(amount: Amount) -> String {
    let negative = amount < 0;
    let digits = amount.abs().to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if negative { format!("-{out}") } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_thousands() {
        assert_eq!(format_amount(0), "0");
        assert_eq!(format_amount(999), "999");
        assert_eq!(format_amount(1_000), "1,000");
        assert_eq!(format_amount(1_000_000), "1,000,000");
        assert_eq!(format_amount(-12_345), "-12,345");
    }

    #[test]
    fn balances_do_not_cross_units() {
        let mut balance = Balance::new();
        add(&mut balance, "token", 1_000_000);
        add(&mut balance, "积分", 2_000);
        add(&mut balance, "token", 500);
        assert_eq!(amount_for(&balance, "token"), 1_000_500);
        assert_eq!(amount_for(&balance, "积分"), 2_000);
        assert_eq!(amount_for(&balance, "Credits"), 0);
        assert_eq!(balance.len(), 2);
    }
}
