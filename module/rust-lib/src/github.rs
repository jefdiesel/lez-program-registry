//! What the module fetches for an app's three checks and for a held-in-trust claim: the SDK's
//! GitHub reader (`lezreg_sdk::github`), shared with `lezreg` so both refuse redirects, proxies
//! and every host but `raw.githubusercontent.com` and `api.github.com` the same way.

pub use lezreg_sdk::github::*;

#[cfg(test)]
pub mod tests {
    pub use lezreg_sdk::github::testing::{Fixtures, releases_fixture};
}
