//! Groups of models that belong together, such as the parts of one print.
//!
//! A model is in at most one group. A group is only shown while at least two of its
//! parts are on disk; parts in the trash keep their group so a restore brings it back.

use std::collections::{BTreeMap, HashSet};

use rusqlite::{Transaction, params, params_from_iter};
use serde::Serialize;

use super::{Db, Result, index_search, user_error};

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: i64,
    pub name: String,
    /// Parts on disk.
    pub count: i64,
}

/// Models that look like parts of one thing, offered for grouping.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupSuggestion {
    pub name: String,
    pub dir: String,
    pub file_ids: Vec<i64>,
    pub names: Vec<String>,
}

impl Db {
    /// Groups with at least two parts on disk, by name.
    pub fn groups(&self) -> Result<Vec<Group>> {
        let mut stmt = self.conn.prepare(
            "SELECT g.id, g.name, count(f.id) FROM model_groups g
             JOIN files f ON f.group_id = g.id AND f.status != 3
             GROUP BY g.id HAVING count(f.id) >= 2
             ORDER BY g.name COLLATE NOCASE",
        )?;
        stmt.query_map([], |r| {
            Ok(Group {
                id: r.get(0)?,
                name: r.get(1)?,
                count: r.get(2)?,
            })
        })?
        .collect()
    }

    /// Makes a new group of these models, taking them out of any group they were in.
    pub fn create_group(&mut self, name: &str, file_ids: &[i64]) -> Result<Group> {
        let name = group_name(name)?;
        if file_ids.len() < 2 {
            return Err(user_error("a group needs at least two models".into()));
        }
        let tx = self.conn.transaction()?;
        tx.execute("INSERT INTO model_groups (name) VALUES (?1)", [&name])?;
        let id = tx.last_insert_rowid();
        let before = groups_of(&tx, file_ids)?;
        assign(&tx, Some(id), file_ids)?;
        prune(&tx, &before)?;
        tx.commit()?;
        Ok(Group {
            id,
            name,
            count: file_ids.len() as i64,
        })
    }

    pub fn add_to_group(&mut self, group_id: i64, file_ids: &[i64]) -> Result<()> {
        let tx = self.conn.transaction()?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM model_groups WHERE id = ?1)",
            [group_id],
            |r| r.get(0),
        )?;
        if !exists {
            return Err(user_error("the group no longer exists".into()));
        }
        let before = groups_of(&tx, file_ids)?;
        assign(&tx, Some(group_id), file_ids)?;
        prune(&tx, &before)?;
        tx.commit()
    }

    /// Takes models out of their groups; a group left with one part is dissolved.
    pub fn remove_from_group(&mut self, file_ids: &[i64]) -> Result<()> {
        let tx = self.conn.transaction()?;
        let before = groups_of(&tx, file_ids)?;
        assign(&tx, None, file_ids)?;
        prune(&tx, &before)?;
        tx.commit()
    }

    pub fn rename_group(&mut self, id: i64, name: &str) -> Result<()> {
        let name = group_name(name)?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE model_groups SET name = ?2 WHERE id = ?1",
            params![id, name],
        )?;
        reindex_members(&tx, &[id])?;
        tx.commit()
    }

    /// Adds guide images (names from `ImageStore`) after the group's current ones.
    /// An image the group already has keeps its place.
    pub fn add_group_images(&mut self, id: i64, images: &[String]) -> Result<()> {
        let tx = self.conn.transaction()?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM model_groups WHERE id = ?1)",
            [id],
            |r| r.get(0),
        )?;
        if !exists {
            return Err(user_error("the group no longer exists".into()));
        }
        {
            let mut insert = tx.prepare(
                "INSERT OR IGNORE INTO group_images (group_id, image, position)
                 SELECT ?1, ?2, coalesce(max(position) + 1, 0) FROM group_images WHERE group_id = ?1",
            )?;
            for image in images {
                insert.execute(params![id, image])?;
            }
        }
        tx.commit()
    }

    /// Removes one guide image from a group, or all of them with `None`.
    pub fn remove_group_image(&mut self, id: i64, image: Option<&str>) -> Result<()> {
        self.conn.execute(
            "DELETE FROM group_images WHERE group_id = ?1 AND (?2 IS NULL OR image = ?2)",
            params![id, image],
        )?;
        Ok(())
    }

    /// Guide images some group still uses; the rest can be deleted.
    pub fn group_images(&self) -> Result<HashSet<String>> {
        let mut stmt = self.conn.prepare("SELECT DISTINCT image FROM group_images")?;
        stmt.query_map([], |r| r.get(0))?.collect()
    }

    /// Dissolves a group; its models stay, ungrouped.
    pub fn delete_group(&mut self, id: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        dissolve(&tx, id)?;
        tx.commit()
    }

    /// Ungrouped models under a folder whose names share a stem, such as
    /// `dragon_head.stl` and `dragon_body.stl`, one suggestion per folder and stem.
    pub fn group_suggestions(&self, root_id: i64, dir: &str) -> Result<Vec<GroupSuggestion>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, dir, name FROM files
             WHERE root_id = ?1 AND status != 3 AND group_id IS NULL
               AND (?2 = '' OR dir = ?2 OR substr(dir, 1, length(?2) + 1) = ?2 || '/')
             ORDER BY dir, name COLLATE NOCASE",
        )?;
        let rows = stmt
            .query_map(params![root_id, dir], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>>>()?;

        let mut clusters: BTreeMap<(String, String), Vec<(i64, String)>> = BTreeMap::new();
        for (id, dir, name) in rows {
            let key = stem_key(&name);
            clusters.entry((dir, key)).or_default().push((id, name));
        }
        Ok(clusters
            .into_iter()
            .filter(|(_, files)| files.len() >= 2)
            .map(|((dir, key), files)| {
                let stems: Vec<&str> = files.iter().map(|(_, n)| stem(n)).collect();
                let prefix = common_prefix(&stems);
                let name = if prefix.chars().count() >= 3 { prefix } else { key };
                GroupSuggestion {
                    name,
                    dir,
                    file_ids: files.iter().map(|(id, _)| *id).collect(),
                    names: files.into_iter().map(|(_, n)| n).collect(),
                }
            })
            .collect())
    }
}

fn group_name(name: &str) -> Result<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    match name.chars().count() {
        0 => Err(user_error("group name is empty".into())),
        121.. => Err(user_error("group name is longer than 120 characters".into())),
        _ => Ok(name),
    }
}

/// Groups the models are in now.
fn groups_of(tx: &Transaction, file_ids: &[i64]) -> Result<Vec<i64>> {
    let placeholders = vec!["?"; file_ids.len()].join(",");
    let mut stmt = tx.prepare(&format!(
        "SELECT DISTINCT group_id FROM files WHERE group_id IS NOT NULL AND id IN ({placeholders})"
    ))?;
    stmt.query_map(params_from_iter(file_ids), |r| r.get(0))?
        .collect()
}

fn assign(tx: &Transaction, group: Option<i64>, file_ids: &[i64]) -> Result<()> {
    let mut stmt = tx.prepare("UPDATE files SET group_id = ?2 WHERE id = ?1")?;
    for id in file_ids {
        stmt.execute(params![id, group])?;
        index_search(tx, *id)?;
    }
    Ok(())
}

/// Dissolves groups that lost parts and have fewer than two left on disk.
fn prune(tx: &Transaction, groups: &[i64]) -> Result<()> {
    for &id in groups {
        let left: i64 = tx.query_row(
            "SELECT count(*) FROM files WHERE group_id = ?1 AND status != 3",
            [id],
            |r| r.get(0),
        )?;
        if left < 2 {
            dissolve(tx, id)?;
        }
    }
    Ok(())
}

fn dissolve(tx: &Transaction, id: i64) -> Result<()> {
    let members: Vec<i64> = {
        let mut stmt = tx.prepare("SELECT id FROM files WHERE group_id = ?1")?;
        stmt.query_map([id], |r| r.get(0))?.collect::<Result<_>>()?
    };
    tx.execute("DELETE FROM model_groups WHERE id = ?1", [id])?;
    members.iter().try_for_each(|m| index_search(tx, *m))
}

fn reindex_members(tx: &Transaction, groups: &[i64]) -> Result<()> {
    let mut stmt = tx.prepare("SELECT id FROM files WHERE group_id = ?1")?;
    for g in groups {
        let members: Vec<i64> = stmt.query_map([g], |r| r.get(0))?.collect::<Result<_>>()?;
        members.iter().try_for_each(|m| index_search(tx, *m))?;
    }
    Ok(())
}

/// Characters that split a name into words, e.g. `dragon_wing-L (2)`.
const SEPARATORS: [char; 6] = ['_', '-', ' ', '.', '(', '['];

/// File name without its extension.
fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

/// What parts of one model share: the start of the name up to the first separator.
fn stem_key(name: &str) -> String {
    let stem = stem(name);
    let cut = stem
        .char_indices()
        .find(|&(i, c)| i > 0 && SEPARATORS.contains(&c))
        .map_or(stem.len(), |(i, _)| i);
    stem[..cut].to_lowercase()
}

/// Longest common start of the names, without trailing separators.
fn common_prefix(names: &[&str]) -> String {
    let Some(first) = names.first() else {
        return String::new();
    };
    let mut end = first.len();
    for name in &names[1..] {
        end = first
            .char_indices()
            .zip(name.chars())
            .find(|((_, a), b)| !a.eq_ignore_ascii_case(b))
            .map_or(end.min(name.len()), |((i, _), _)| i)
            .min(end);
    }
    first[..end].trim_end_matches(SEPARATORS).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tests::{finish, found, scan};
    use crate::db::{ModelQuery, Sort};

    fn library(db: &mut Db, names: &[&str]) -> Vec<i64> {
        let root = db.add_root("/r").unwrap();
        let files = names
            .iter()
            .enumerate()
            .map(|(i, n)| found(n, i as i64 + 1))
            .collect();
        let jobs = scan(db, &root, files);
        finish(db, &jobs, |j| j.size as u8);
        let mut ids: Vec<(String, i64)> = jobs
            .iter()
            .map(|j| {
                (
                    j.path.file_name().unwrap().to_str().unwrap().to_string(),
                    j.file_id,
                )
            })
            .collect();
        ids.sort_by_key(|(n, _)| names.iter().position(|x| x.ends_with(n.as_str())).unwrap());
        ids.into_iter().map(|(_, id)| id).collect()
    }

    fn query(db: &Db, q: ModelQuery) -> Vec<(String, bool)> {
        db.query_models(&ModelQuery { limit: 50, ..q })
            .unwrap()
            .items
            .into_iter()
            .map(|m| (m.name, m.matched))
            .collect()
    }

    fn search(db: &Db, text: &str) -> Vec<(String, bool)> {
        query(
            db,
            ModelQuery {
                text: Some(text.into()),
                ..Default::default()
            },
        )
    }

    #[test]
    fn a_match_brings_its_whole_group_right_after_it() {
        let mut db = Db::open_in_memory().unwrap();
        let ids = library(
            &mut db,
            &["a_box.stl", "head.stl", "m_lamp.stl", "tail.stl", "z_wing.stl"],
        );
        db.create_group("Dragon", &[ids[1], ids[3], ids[4]]).unwrap();

        // Only z_wing matches; head and tail follow it, after m_lamp.
        assert_eq!(
            search(&db, "wing"),
            [
                ("z_wing.stl".into(), true),
                ("head.stl".into(), false),
                ("tail.stl".into(), false)
            ]
        );
        // Without a search the group sits where its first part is, parts together.
        let all: Vec<String> = query(&db, ModelQuery::default())
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        assert_eq!(
            all,
            ["a_box.stl", "head.stl", "tail.stl", "z_wing.stl", "m_lamp.stl"]
        );
        // Descending: the group anchors on its best-placed part, z_wing.
        let desc: Vec<String> = query(
            &db,
            ModelQuery {
                sort: Sort::Name,
                descending: true,
                ..Default::default()
            },
        )
        .into_iter()
        .map(|(n, _)| n)
        .collect();
        assert_eq!(
            desc,
            ["z_wing.stl", "tail.stl", "head.stl", "m_lamp.stl", "a_box.stl"]
        );
        // The group name is searchable.
        assert_eq!(search(&db, "drag").len(), 3);
        assert_eq!(search(&db, "dr").len(), 3, "short words too");
    }

    #[test]
    fn folder_and_format_filters_do_not_expand_groups() {
        let mut db = Db::open_in_memory().unwrap();
        let ids = library(&mut db, &["kit/a.stl", "kit/b.stl", "other/c.stl"]);
        db.create_group("Kit", &ids).unwrap();
        let in_kit = query(
            &db,
            ModelQuery {
                root_id: Some(db.roots().unwrap()[0].id),
                dir: Some("kit".into()),
                ..Default::default()
            },
        );
        assert_eq!(in_kit.len(), 2);
        let none = query(
            &db,
            ModelQuery {
                formats: vec!["3mf".into()],
                ..Default::default()
            },
        );
        assert!(none.is_empty());
    }

    #[test]
    fn collapsed_groups_show_one_card_unless_expanded() {
        let mut db = Db::open_in_memory().unwrap();
        let ids = library(&mut db, &["a.stl", "b.stl", "c.stl", "d.stl"]);
        let group = db.create_group("Set", &ids[1..]).unwrap();
        let q = |expanded: Vec<i64>| {
            db.query_models(&ModelQuery {
                collapse_groups: true,
                expanded,
                limit: 50,
                ..Default::default()
            })
            .unwrap()
        };
        let collapsed = q(vec![]);
        assert_eq!(collapsed.total, 2);
        let info = collapsed.items[1].group.clone().unwrap();
        assert_eq!(
            (info.name.as_str(), info.index, info.size, info.in_view),
            ("Set", 1, 3, 3)
        );
        assert_eq!(q(vec![group.id]).total, 4);
    }

    #[test]
    fn groups_need_two_parts_and_survive_the_trash() {
        let mut db = Db::open_in_memory().unwrap();
        let ids = library(&mut db, &["a.stl", "b.stl", "c.stl"]);
        assert!(db.create_group("Solo", &ids[..1]).is_err());
        db.create_group("Trio", &ids).unwrap();

        db.file_trashed(ids[0]).unwrap();
        db.file_trashed(ids[1]).unwrap();
        // One part left on disk: not shown as a group, but not forgotten.
        assert!(db.groups().unwrap().is_empty());
        assert_eq!(query(&db, ModelQuery::default()).len(), 1);
        let page = db
            .query_models(&ModelQuery {
                limit: 5,
                ..Default::default()
            })
            .unwrap();
        assert!(page.items[0].group.is_none());

        // Removing parts explicitly dissolves a group left with one.
        let mut db = Db::open_in_memory().unwrap();
        let ids = library(&mut db, &["a.stl", "b.stl", "c.stl"]);
        db.create_group("Trio", &ids).unwrap();
        db.remove_from_group(&ids[..1]).unwrap();
        assert_eq!(db.groups().unwrap()[0].count, 2);
        db.remove_from_group(&ids[1..2]).unwrap();
        assert!(db.groups().unwrap().is_empty());
    }

    #[test]
    fn moving_models_between_groups_prunes_the_old_one() {
        let mut db = Db::open_in_memory().unwrap();
        let ids = library(&mut db, &["a.stl", "b.stl", "c.stl", "d.stl"]);
        let first = db.create_group("First", &ids[..2]).unwrap();
        let second = db.create_group("Second", &ids[2..]).unwrap();
        db.add_to_group(second.id, &ids[..1]).unwrap();
        // First lost a part and has one left: dissolved.
        let groups = db.groups().unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!((groups[0].id, groups[0].count), (second.id, 3));
        assert!(db.add_to_group(first.id, &ids[1..2]).is_err());
        db.rename_group(second.id, "Renamed").unwrap();
        assert_eq!(search(&db, "renamed").len(), 3);
        db.delete_group(second.id).unwrap();
        assert!(search(&db, "renamed").is_empty());
    }

    #[test]
    fn suggests_groups_by_shared_name_stem() {
        let mut db = Db::open_in_memory().unwrap();
        library(
            &mut db,
            &[
                "dragon/Dragon_head.stl",
                "dragon/Dragon_wing_L.stl",
                "dragon/dragon-tail.3mf",
                "dragon/base.stl",
                "misc/benchy.stl",
                "misc/vase.stl",
            ],
        );
        let root = db.roots().unwrap()[0].id;
        let s = db.group_suggestions(root, "").unwrap();
        assert_eq!(s.len(), 1);
        assert!(s[0].name.eq_ignore_ascii_case("dragon"), "{}", s[0].name);
        assert_eq!(s[0].dir, "dragon");
        assert_eq!(s[0].file_ids.len(), 3);
        // Already grouped models are not suggested again.
        db.create_group("Dragon", &s[0].file_ids).unwrap();
        assert!(db.group_suggestions(root, "dragon").unwrap().is_empty());
    }

    #[test]
    fn groups_keep_several_guide_images_in_order() {
        let mut db = Db::open_in_memory().unwrap();
        let ids = library(&mut db, &["a.stl", "b.stl"]);
        let g = db.create_group("Pair", &ids).unwrap();
        let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        db.add_group_images(g.id, &names(&["front.png", "back.jpg"]))
            .unwrap();
        db.add_group_images(g.id, &names(&["front.png", "side.webp"]))
            .unwrap();
        let images = |db: &Db| {
            let page = db
                .query_models(&ModelQuery {
                    limit: 5,
                    ..Default::default()
                })
                .unwrap();
            page.items[0].group.as_ref().unwrap().images.clone()
        };
        assert_eq!(images(&db), ["front.png", "back.jpg", "side.webp"]);
        assert_eq!(db.group_images().unwrap().len(), 3);

        db.remove_group_image(g.id, Some("back.jpg")).unwrap();
        assert_eq!(images(&db), ["front.png", "side.webp"]);
        db.remove_group_image(g.id, None).unwrap();
        assert!(images(&db).is_empty());
        assert!(db.add_group_images(999, &names(&["x.png"])).is_err());

        // Dissolving a group frees its images for the sweep.
        db.add_group_images(g.id, &names(&["x.png"])).unwrap();
        db.delete_group(g.id).unwrap();
        assert!(db.group_images().unwrap().is_empty());
    }

    #[test]
    fn name_helpers() {
        assert_eq!(stem_key("Dragon_head.stl"), "dragon");
        assert_eq!(stem_key("_x.stl"), "_x");
        assert_eq!(stem_key("benchy.stl"), "benchy");
        assert_eq!(
            common_prefix(&["Robot_arm_L", "Robot_arm_R", "robot_body"]),
            "Robot"
        );
        assert_eq!(common_prefix(&["ab", "abc"]), "ab");
    }
}
