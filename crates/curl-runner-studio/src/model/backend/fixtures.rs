//! The mock's fixed data: the accounts, and the Shipping API collection Acme
//! shares (boards OpenShared and ReadOnly). Placeholders only.

use super::{Account, SharedVar, SignInMethod, SyncFile, TeamRef};
use curl_runner_cloud_proto::{Plan, Role};

/// The version every mocked server reports (board SignIn).
pub const SERVER_VERSION: &str = "2.1.1";
/// What `Test connection` measures (board SignIn).
pub const CONNECTION_MS: u64 = 42;

/// The teammate who pushes the conflicting change (board SyncConflict).
pub const CONFLICT_AUTHOR: &str = "Sam";

/// The org that owns the shared fixture.
pub const SHIPPING_ORG: &str = "Acme";
pub const SHIPPING_NAME: &str = "Shipping API";
/// The version Acme last published.
pub const SHIPPING_VERSION: u32 = 3;
/// The token of the fixture's link (board OpenShared).
pub const SHIPPING_TOKEN: &str = "crsl_7Kx2Qm";
/// The folders the summary card names (board OpenShared).
pub const SHIPPING_SUMMARY: &str = "rates, labels, tracking";
/// How long ago Acme last pushed it.
pub const SHIPPING_UPDATED_DAYS_AGO: i64 = 3;

/// The team the signed-in account shares as. Accounts carry no team
/// until plan 3b; the mock's shares are Acme's.
#[cfg(test)]
pub const OWNER_TEAM: &str = "Acme";

/// The handoff code the mock's `sign_in_url` sends back.
pub const MOCK_CODE: &str = "crh_mock";
/// A handoff code the mock redeems for Maria (tests).
pub const EMAIL_CODE: &str = "crh_mock_email";

/// The account a sign-in gets: Jamie (GitHub), or Maria (email, the
/// customer on the shared boards) for [`EMAIL_CODE`].
pub fn account(code: &str) -> Account {
    if code == EMAIL_CODE {
        Account {
            name: "Maria".into(),
            email: "maria@example.com".into(),
            provider: Some(SignInMethod::Email),
            teams: Vec::new(),
        }
    } else {
        Account {
            name: "Jamie Rivera".into(),
            email: "jamie@acme.dev".into(),
            provider: Some(SignInMethod::Github),
            teams: vec![acme()],
        }
    }
}

/// Jamie's team: Acme, on the Team plan, Jamie its owner.
pub fn acme() -> TeamRef {
    TeamRef {
        slug: "acme".into(),
        name: "Acme".into(),
        role: Role::Owner,
        plan: Plan::Team,
    }
}

/// The variables the Shipping API asks for (board OpenShared), required
/// first.
pub fn shipping_variables() -> Vec<SharedVar> {
    vec![
        SharedVar {
            name: "BASE_URL".into(),
            description: "Suggested by Acme for Production. You can change it.".into(),
            required: true,
            secret: false,
            default: Some("https://api.example.com/shipping".into()),
            locked: false,
        },
        SharedVar {
            name: "API_TOKEN".into(),
            description: "Your own token from your Acme dashboard.".into(),
            required: true,
            secret: true,
            default: None,
            locked: false,
        },
        SharedVar {
            name: "ACCOUNT_ID".into(),
            description: "Only used by the labels requests.".into(),
            required: false,
            secret: false,
            default: None,
            locked: false,
        },
        SharedVar {
            name: "CURRENCY".into(),
            description: "The currency rates are quoted in.".into(),
            required: false,
            secret: false,
            default: Some("usd".into()),
            locked: true,
        },
    ]
}

/// The Shipping API's 12 request files.
pub fn shipping_snapshot() -> Vec<SyncFile> {
    SHIPPING_FILES
        .iter()
        .map(|&(rel, text)| SyncFile::new(rel, text))
        .collect()
}

/// `rates/get-rates.yaml` is the ReadOnly board's editor, line for line.
const SHIPPING_FILES: [(&str, &str); 12] = [
    (
        "rates/get-rates.yaml",
        r#"# Quote rates for a parcel across carriers
request:
  name: Get rates
  url: ${BASE_URL}/v2/rates
  method: POST
  headers:
    Authorization: Bearer ${API_TOKEN}
    Content-Type: application/json
  body:
    from_zip: "10001"
    to_zip: "94105"
    weight_kg: 1.2
  expect:
    status: 200
    body:
      rates:
        length: "> 0"
"#,
    ),
    (
        "rates/list-carriers.yaml",
        r"# The carriers that can quote this account
request:
  name: List carriers
  url: ${BASE_URL}/v2/carriers?currency=${CURRENCY}
  method: GET
  headers:
    Authorization: Bearer ${API_TOKEN}
  expect:
    status: 200
",
    ),
    (
        "rates/validate-address.yaml",
        r#"# Check an address before quoting
request:
  name: Validate address
  url: ${BASE_URL}/v2/addresses/validate
  method: POST
  headers:
    Authorization: Bearer ${API_TOKEN}
    Content-Type: application/json
  body:
    line1: 1 Market St
    city: San Francisco
    zip: "94105"
    country: US
  expect:
    status: 200
"#,
    ),
    (
        "labels/create-label.yaml",
        r"# Buy a label for a quoted rate
request:
  name: Create label
  url: ${BASE_URL}/v2/accounts/${ACCOUNT_ID}/labels
  method: POST
  headers:
    Authorization: Bearer ${API_TOKEN}
    Content-Type: application/json
  body:
    carrier: ground
    weight_kg: 1.2
  expect:
    status: 201
",
    ),
    (
        "labels/get-label.yaml",
        r"request:
  name: Get label
  url: ${BASE_URL}/v2/accounts/${ACCOUNT_ID}/labels/lbl_1042
  method: GET
  headers:
    Authorization: Bearer ${API_TOKEN}
  expect:
    status: 200
",
    ),
    (
        "labels/list-labels.yaml",
        r"request:
  name: List labels
  url: ${BASE_URL}/v2/accounts/${ACCOUNT_ID}/labels
  method: GET
  headers:
    Authorization: Bearer ${API_TOKEN}
  expect:
    status: 200
",
    ),
    (
        "labels/void-label.yaml",
        r"# Void a label that was never used
request:
  name: Void label
  url: ${BASE_URL}/v2/accounts/${ACCOUNT_ID}/labels/lbl_1042
  method: DELETE
  headers:
    Authorization: Bearer ${API_TOKEN}
  expect:
    status: 204
",
    ),
    (
        "tracking/get-tracking.yaml",
        r"request:
  name: Get tracking
  url: ${BASE_URL}/v2/tracking/1Z999
  method: GET
  headers:
    Authorization: Bearer ${API_TOKEN}
  expect:
    status: 200
",
    ),
    (
        "tracking/list-events.yaml",
        r"request:
  name: List tracking events
  url: ${BASE_URL}/v2/tracking/1Z999/events
  method: GET
  headers:
    Authorization: Bearer ${API_TOKEN}
  expect:
    status: 200
",
    ),
    (
        "tracking/subscribe.yaml",
        r"# Get pushed updates for a parcel
request:
  name: Subscribe to tracking
  url: ${BASE_URL}/v2/tracking/1Z999/subscriptions
  method: POST
  headers:
    Authorization: Bearer ${API_TOKEN}
    Content-Type: application/json
  body:
    url: https://hooks.example.com/tracking
  expect:
    status: 201
",
    ),
    (
        "webhooks/create-webhook.yaml",
        r"request:
  name: Create webhook
  url: ${BASE_URL}/v2/webhooks
  method: POST
  headers:
    Authorization: Bearer ${API_TOKEN}
    Content-Type: application/json
  body:
    url: https://hooks.example.com/shipping
    events:
      - label.created
      - tracking.updated
  expect:
    status: 201
",
    ),
    (
        "webhooks/delete-webhook.yaml",
        r"request:
  name: Delete webhook
  url: ${BASE_URL}/v2/webhooks/wh_7
  method: DELETE
  headers:
    Authorization: Bearer ${API_TOKEN}
  expect:
    status: 204
",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use curl_runner_core::lint::{LintOutcome, lint_text};

    #[test]
    fn fixture_snapshot_parses_as_curl_runner_yaml() {
        let files = shipping_snapshot();
        assert_eq!(files.len(), 12);
        for top in ["rates/", "labels/", "tracking/", "webhooks/"] {
            assert!(files.iter().any(|f| f.rel.starts_with(top)), "{top}");
        }
        for f in &files {
            assert!(f.text.contains("${BASE_URL}"), "{}", f.rel.display());
            assert!(f.text.contains("${API_TOKEN}"), "{}", f.rel.display());
            match lint_text(&f.text).expect("no crash") {
                LintOutcome::ParseError(e) => panic!("{}: {e}", f.rel.display()),
                // Lint clean: not even an info, so the board's editor
                // shows no squiggle.
                LintOutcome::Linted { issues, .. } => {
                    assert!(issues.is_empty(), "{}: {issues:?}", f.rel.display());
                }
            }
        }
    }

    #[test]
    fn variables_match_the_board() {
        let vars = shipping_variables();
        let names: Vec<_> = vars.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["BASE_URL", "API_TOKEN", "ACCOUNT_ID", "CURRENCY"]);
        assert_eq!(
            vars[0].default.as_deref(),
            Some("https://api.example.com/shipping")
        );
        // BASE_URL is suggested (OpenShared: "You can change it"); CURRENCY
        // is locked (Environments: `Shared by Acme`).
        assert!(!vars[0].locked);
        assert!(vars[3].locked && vars[3].default.as_deref() == Some("usd"));
        assert!(
            vars.iter()
                .all(|v| !v.locked || (!v.secret && v.default.is_some()))
        );
        assert!(vars[0].required && vars[1].required && !vars[2].required);
        assert!(vars[1].secret && vars[1].default.is_none());
    }
}
