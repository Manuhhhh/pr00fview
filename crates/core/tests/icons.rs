//! Which declared icon a file gets.
use pr00fview_core::domain::icons::Icons;

#[test]
fn the_whole_name_wins_over_the_longest_suffix() {
    let icons: Icons<u8> = [("Makefile", 1), ("rs", 2), ("test.ts", 3), ("ts", 4)]
        .into_iter()
        .map(|(key, icon)| (key.to_owned(), icon))
        .collect();
    for (file, icon) in [
        ("dir/Makefile", Some(&1)),
        ("lib.rs", Some(&2)),
        ("LIB.RS", Some(&2)),
        ("a.test.ts", Some(&3)),
        ("a.ts", Some(&4)),
        ("makefile", None),
        ("plain", None),
    ] {
        assert_eq!(icons.find(file.as_ref()), icon, "{file}");
    }
}
