//! The shipped self-test must pass in the development build too. If a change
//! to the packer alters the reference layout, update the constants in
//! `selftest.rs` deliberately.
#[test]
fn builtin_selftest_passes() {
    let rep = pn_engine::selftest::run(&|_| {});
    for c in &rep.checks {
        assert!(c.pass, "{}: {}", c.name, c.detail);
    }
    assert!(rep.seconds < 60.0);
}
