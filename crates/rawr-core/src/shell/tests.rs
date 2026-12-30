use std::env;

use indoc::indoc;

use super::writes;

fn written(command: &str) -> Vec<String> {
    writes(command, Some("/work/app"))
}

#[test]
fn redirects_write_their_targets() {
    assert_eq!(written("echo hi > notes.txt"), ["/work/app/notes.txt"]);
    assert_eq!(written("printf x >> /tmp/log.txt 2>&1"), ["/tmp/log.txt"]);
    assert_eq!(written("make 2> errors.txt"), ["/work/app/errors.txt"]);
    assert_eq!(written("ls >/dev/null 2>&1"), Vec::<String>::new());
    assert_eq!(written("cmd 2>&1 | rg x"), Vec::<String>::new());
}

#[test]
fn a_here_string_word_is_input_not_a_file() {
    assert_eq!(
        writes("tee <<< data out.log", Some("/work")),
        ["/work/out.log"]
    );
    assert_eq!(
        writes("tee <<<data out.log", Some("/work")),
        ["/work/out.log"]
    );
    assert_eq!(
        writes(r#"tee <<< "a > b" out.log"#, Some("/work")),
        ["/work/out.log"]
    );
}

#[test]
fn cd_moves_where_relative_paths_land() {
    assert_eq!(
        written("cd ../other && sed -i 's/a/b/' src/lib.rs; tee out.log < in.log"),
        ["/work/other/src/lib.rs", "/work/other/out.log"]
    );
}

#[test]
fn in_place_editors_write_their_files() {
    assert_eq!(
        written("sd -F 'old' 'new' a.md b.md"),
        ["/work/app/a.md", "/work/app/b.md"]
    );
    assert_eq!(written("sed -n 1,5p a.md"), Vec::<String>::new());
    assert_eq!(written("sed -i -e 's/x/y/' c.md"), ["/work/app/c.md"]);
    assert_eq!(written("perl -pi -e 's/x/y/' d.md"), ["/work/app/d.md"]);
}

#[test]
fn variables_the_command_sets_are_put_in() {
    assert_eq!(
        written(indoc! {r#"
            D=/tmp/box; cat > "$D/plan.md" <<'EOF'
            not > a/file
            EOF
            echo done > ${D}/done"#}),
        ["/tmp/box/plan.md", "/tmp/box/done"]
    );
    assert_eq!(written("cat > $UNSET/x.md"), Vec::<String>::new());
    assert_eq!(written("cat > out-*.md"), Vec::<String>::new());
}

#[test]
fn tilde_paths_resolve_under_home() {
    if let Ok(home) = env::var("HOME")
        && home.starts_with('/')
        && home.len() > 1
    {
        let normalized = home.trim_end_matches('/');
        assert_eq!(
            written("echo hi > ~/notes.txt"),
            [format!("{normalized}/notes.txt")]
        );
        assert_eq!(written("echo hi > ~"), [normalized.to_owned()]);
    }
}
