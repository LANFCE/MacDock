import unittest
import architecture as audit


class Architecture(unittest.TestCase):
    def test_crate_paths_and_nested_groups_ignore_samples(self):
        self.assertEqual(audit.roots('''
            use crate::{dock::{A,B}, platform::window as win, runtime::{Ev, push}};
            use crate::settings;
            fn read() { crate::config::load(); }
            // crate::not_a_module
            /* crate::also_ignored */
            const LABEL: &str = r#"crate::example"#;
            let quote = "crate::sample";
        '''), {"dock", "platform", "runtime", "settings", "config"})

    def test_entry_aliases_do_not_hide_legacy_dependencies(self):
        aliases = audit.aliases_for_entry(
            "use rendering::{gfx, backdrop};\nuse editor::notes;\nuse std::path;",
            {"rendering": "rendering", "editor": "editor"},
        )
        self.assertEqual(aliases["gfx"], "rendering")
        self.assertEqual(aliases["notes"], "editor")
        self.assertNotIn("path", aliases)
        self.assertEqual(audit.roots("use editor::notes;\nfn main() { gfx::init() }", aliases), {"gfx"})

    def test_mutual_edges_and_reordered_files(self):
        before = {
            "src/main.rs": "mod a;\nmod b;\n",
            "src/a.rs": "use crate::b::other;\n\nfn work() {}\n",
            "src/b.rs": "use crate::{a::work};\n",
        }
        after = {
            "src/main.rs": "mod ui;\nmod api;\n",
            "src/ui/mod.rs": "use crate::api::other;\n",
            "src/ui/view.rs": "use crate::api::other;\n",
            "src/api/mod.rs": "fn other() {}\n",
            "src/api/new.rs": "fn f() {}\n",
        }
        paths = {
            "src/main.rs": ["src/main.rs"],
            "src/a.rs": ["src/ui/mod.rs", "src/ui/view.rs"],
            "src/b.rs": ["src/api/mod.rs"],
        }
        data = audit.comparison(before, after, paths)
        self.assertEqual(data["baseline"]["dependencies"]["mutual"], [("api", "ui")])
        self.assertEqual(data["current"]["dependencies"]["directed"], 1)
        self.assertEqual(data["current"]["dependencies"]["mutual"], [])
        self.assertEqual(data["unmapped_current"], ["src/api/new.rs"])
        self.assertEqual(data["top_changes"][0], ["src/a.rs", 3, "src/ui/mod.rs", 1, 2])
        self.assertEqual(data["baseline"]["lines"], 6)
        self.assertEqual(data["baseline"]["nonblank"], 5)
        paths["src/a.rs"].append("src/ui/removed.rs")
        with self.assertRaises(ValueError):
            audit.comparison(before, after, paths)


if __name__ == "__main__":
    unittest.main()
