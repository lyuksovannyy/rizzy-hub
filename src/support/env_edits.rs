//! Saving an environment somebody edited while the hub itself wrote to it: a deploy adds and
//! changes variables, some of them kept nowhere else.

use std::collections::{BTreeMap, BTreeSet};

use crate::models::parse_env;

/// `edited` with what changed since the editor was `opened` taken over from `saved`, and the names
/// of those variables. A variable that was edited too stays as edited.
pub fn keep_changes(edited: &str, opened: &str, saved: &str) -> (String, Vec<String>) {
    let [mine, before, now]: [BTreeMap<String, String>; 3] = [edited, opened, saved].map(parse_env);
    let changed: BTreeSet<&str> = before
        .keys()
        .chain(now.keys())
        .filter(|name| before.get(*name) != now.get(*name) && mine.get(*name) == before.get(*name))
        .map(String::as_str)
        .collect();
    if changed.is_empty() {
        return (edited.to_owned(), Vec::new());
    }

    let is_changed = |line: &&str| name_in(line).is_some_and(|name| changed.contains(name));
    let lines: Vec<&str> = edited
        .lines()
        .filter(|line| !is_changed(line))
        .chain(saved.lines().filter(is_changed))
        .collect();

    (
        lines.join("\n") + "\n",
        changed.into_iter().map(str::to_owned).collect(),
    )
}

/// `env` with `new` values: in the place of an empty one of that name, else at the end.
pub fn with_variables(env: &str, new: &[(String, String)]) -> String {
    if new.is_empty() {
        return env.to_owned();
    }

    let mut lines: Vec<String> = env.trim_end().lines().map(str::to_owned).collect();
    for (name, value) in new {
        let line = format!("{name}={value}");
        // The last one counts.
        match lines.iter().rposition(|line| name_in(line) == Some(name)) {
            Some(at) => lines[at] = line,
            None => lines.push(line),
        }
    }

    lines.join("\n") + "\n"
}

fn name_in(line: &str) -> Option<&str> {
    let line = line.trim();

    line.split_once('=')
        .filter(|_| !line.starts_with('#'))
        .map(|(name, _)| name.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_changed_meanwhile_is_kept_beside_the_edits() {
        let opened = "# mine\nPORT=3000\nROOT_URL=http://10.0.0.1/\nTAG=17\nSSO_URL=x\n";
        let saved = "# mine\nPORT=3000\nROOT_URL=https://git.test/\nTAG=18\nADMIN_PASSWORD='a=b'\n";
        let edited = "# mine\nPORT=3001\nROOT_URL=http://10.0.0.1/\nTAG=19\nSSO_URL=x\nNEW=1\n";

        let (kept, names) = keep_changes(edited, opened, saved);

        assert_eq!(
            kept,
            "# mine\nPORT=3001\nTAG=19\nNEW=1\nROOT_URL=https://git.test/\nADMIN_PASSWORD='a=b'\n"
        );
        assert_eq!(names, ["ADMIN_PASSWORD", "ROOT_URL", "SSO_URL"]);
    }

    #[test]
    fn a_new_value_takes_the_place_of_an_empty_one() {
        let new = ["B", "D"].map(|name| (name.to_owned(), "new".to_owned()));

        assert_eq!(
            with_variables("A=1\n# B=old\nB=\nC=3\n\n", &new),
            "A=1\n# B=old\nB=new\nC=3\nD=new\n"
        );
        assert_eq!(with_variables("", &new), "B=new\nD=new\n");
        assert_eq!(with_variables("A=1", &[]), "A=1");
    }

    #[test]
    fn a_variable_taken_out_on_purpose_stays_out() {
        let saved = "PORT=3000\nADMIN_PASSWORD=x\n";

        assert_eq!(
            keep_changes("PORT=3000\n", saved, saved),
            ("PORT=3000\n".to_owned(), Vec::new())
        );
    }
}
