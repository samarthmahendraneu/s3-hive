use std::process::{Command, Output};

fn simulate(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_s3-fly-sim"))
        .args(args)
        .output()
        .expect("run simulator")
}

#[test]
fn defaults_to_seed_42_when_omitted() {
    let output = simulate(&[]);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("(seed=42)"));
}

#[test]
fn uses_an_explicit_valid_seed() {
    let output = simulate(&["--seed", "7"]);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("(seed=7)"));
}

fn assert_invalid_seed(args: &[&str]) {
    let output = simulate(args);
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--seed"));
}

#[test]
fn rejects_a_missing_seed() {
    assert_invalid_seed(&["--seed"]);
}

#[test]
fn rejects_a_nonnumeric_seed() {
    assert_invalid_seed(&["--seed", "oops"]);
}

#[test]
fn rejects_another_option_in_place_of_a_seed() {
    assert_invalid_seed(&["--seed", "--json-out"]);
}

#[test]
fn uses_an_explicit_valid_seed_with_equals() {
    let output = simulate(&["--seed=7"]);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("(seed=7)"));
}

#[test]
fn rejects_an_invalid_or_empty_seed_with_equals() {
    assert_invalid_seed(&["--seed=oops"]);
    assert_invalid_seed(&["--seed="]);
}
