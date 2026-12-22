use mcptools_core::config::Mcp;
use mcptools_core::trace::{authorize, Access, Grants, PermissionKind};

#[test]
fn authorize_applies_operator_policy_before_grants() {
    use PermissionKind::{Read, Spend, Write};
    let policy = mcptools_core::config::parse(
        "[mcp]\ndeny_tools = ['denied']\n[mcp.tool_classes]\nraised_write = 'write'\nraised_spend = 'spend'\nlowered = 'write'\n",
    )
    .unwrap()
    .mcp;
    let none = Grants {
        writes: false,
        spend: false,
    };
    let writes = Grants {
        writes: true,
        spend: false,
    };
    let spend = Grants {
        writes: false,
        spend: true,
    };
    let both = Grants {
        writes: true,
        spend: true,
    };
    let allowed = |required| Access::Allowed { required };
    let needs = |required| Access::NeedsGrant { required };
    let cases = [
        ("denied", Read, both, Access::DeniedByOperator),
        ("denied", Spend, none, Access::DeniedByOperator),
        ("raised_write", Read, none, needs(Write)),
        ("raised_write", Read, spend, needs(Write)),
        ("raised_write", Read, writes, allowed(Write)),
        ("raised_spend", Read, writes, needs(Spend)),
        ("raised_spend", Read, spend, allowed(Spend)),
        ("lowered", Spend, writes, needs(Spend)),
        ("other", Read, none, allowed(Read)),
        ("other", Write, none, needs(Write)),
        ("other", Write, writes, allowed(Write)),
        ("other", Spend, writes, needs(Spend)),
        ("other", Spend, spend, allowed(Spend)),
    ];
    for (tool, base, grants, expected) in cases {
        assert_eq!(
            authorize(tool, base, grants, &policy),
            expected,
            "{tool} {base:?} {grants:?}"
        );
    }
    assert_eq!(authorize("x", Read, none, &Mcp::default()), allowed(Read));
}
