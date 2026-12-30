//! ADE 自己的数据：用户建的项目、在 ADE 里开的任务、标签、界面设置。
//! 只显示 ADE 里建的东西：选了已有文件夹，里面原来的 Claude 会话也不会带进来。
//! 存在 ~/Library/Application Support/YOLO ADE/yade.db，只有 ADE 写它，不碰 Claude Code 的任何文件。

use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::Result;
use rusqlite::{params, Connection};

pub struct Store {
    pub(crate) conn: Mutex<Connection>,
}

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS tags(conv TEXT NOT NULL, tag TEXT NOT NULL, PRIMARY KEY(conv, tag));
    CREATE TABLE IF NOT EXISTS project(path TEXT PRIMARY KEY, name TEXT NOT NULL, added_at INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS proj(id TEXT PRIMARY KEY, path TEXT NOT NULL, name TEXT NOT NULL, added_at INTEGER NOT NULL, host TEXT NOT NULL DEFAULT '');
    CREATE TABLE IF NOT EXISTS setting(key TEXT PRIMARY KEY, value TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS model(id TEXT PRIMARY KEY, data TEXT NOT NULL, imported_at INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS project_dir(project TEXT NOT NULL, path TEXT NOT NULL, pos INTEGER NOT NULL, PRIMARY KEY(project, path));
    CREATE TABLE IF NOT EXISTS host(id TEXT PRIMARY KEY, data TEXT NOT NULL, added_at INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS task(id TEXT PRIMARY KEY, project TEXT NOT NULL, cli TEXT NOT NULL, title TEXT NOT NULL, created_at INTEGER NOT NULL);";

/// 在 ADE 里开的一个任务（一个模型会话）
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Task {
    pub id: String,
    pub project: String,
    pub cli: String,
    pub title: String,
    pub created_at: i64,
    /// 在哪台远程机器上跑；本机为空
    pub host: Option<String>,
    /// 远程任务的工作目录（那台机器上的路径）；本机任务为空，用项目目录
    pub cwd: Option<String>,
    /// 协调者派出来的子任务：上级任务 id
    pub parent: Option<String>,
    /// 用的哪个角色；协调者自己记「协调」
    pub role: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// 归档了：列表里收进「已归档」
    pub archived: bool,
}

/// 不选目录的项目放在这里：~/.yolo/ade/<项目名>
pub fn workspace_root() -> PathBuf {
    crate::home().join(".yolo").join("ade")
}

/// 项目名变成目录名：去掉斜杠和开头的点，空的叫「未命名」
pub fn dir_name(name: &str) -> String {
    let s: String = name.trim().chars().map(|c| if matches!(c, '/' | '\\' | ':' | '\0') { '-' } else { c }).collect();
    let s = s.trim_start_matches('.').trim().to_string();
    if s.is_empty() { "未命名".into() } else { s }
}

/// 建表；老库补上后来加的列（已经有了就忽略报错）
fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(SCHEMA)?;
    let _ = conn.execute("ALTER TABLE project ADD COLUMN host TEXT NOT NULL DEFAULT ''", []);
    let _ = conn.execute("ALTER TABLE model ADD COLUMN host TEXT NOT NULL DEFAULT ''", []);
    let _ = conn.execute("ALTER TABLE task ADD COLUMN host TEXT NOT NULL DEFAULT ''", []);
    let _ = conn.execute("ALTER TABLE task ADD COLUMN cwd TEXT NOT NULL DEFAULT ''", []);
    for col in ["parent", "role", "model", "effort"] {
        let _ = conn.execute(&format!("ALTER TABLE task ADD COLUMN {col} TEXT NOT NULL DEFAULT ''"), []);
    }
    let _ = conn.execute("ALTER TABLE task ADD COLUMN archived INTEGER NOT NULL DEFAULT 0", []);
    // 删了先进回收站（记下删的时间），7 天后才真删
    let _ = conn.execute("ALTER TABLE task ADD COLUMN deleted_at INTEGER NOT NULL DEFAULT 0", []);
    // 老库：项目原来以目录为主键（同一个目录只能建一个项目），搬到 proj，id 沿用原目录，任务和关联目录不用改
    conn.execute(
        "INSERT INTO proj(id, path, name, added_at, host) SELECT path, path, name, added_at, host FROM project
         WHERE NOT EXISTS (SELECT 1 FROM proj)",
        [],
    )?;
    Ok(())
}

/// 用户建的项目；host 为空表示在本机
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectRow {
    pub id: String,
    pub path: String,
    pub name: String,
    pub host: Option<String>,
    pub added_at: i64,
}

pub fn default_path() -> PathBuf {
    dirs::data_dir().unwrap_or_else(crate::home).join("YOLO ADE").join("yade.db")
}

impl Store {
    pub fn open(path: PathBuf) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA journal_mode=WAL;")?;
        migrate(&conn)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    pub fn in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        migrate(&conn)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    pub fn tags(&self, conv: &str) -> Vec<String> {
        let conn = self.conn.lock().unwrap();
        let Ok(mut st) = conn.prepare_cached("SELECT tag FROM tags WHERE conv=?1 ORDER BY tag") else { return vec![] };
        st.query_map(params![conv], |r| r.get(0))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    pub fn set_tags(&self, conv: &str, tags: &[String]) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM tags WHERE conv=?1", params![conv])?;
        for t in tags.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
            tx.execute("INSERT OR IGNORE INTO tags(conv, tag) VALUES(?1, ?2)", params![conv, t])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// 用户建的项目，按创建先后排。
    pub fn projects(&self) -> Vec<ProjectRow> {
        let conn = self.conn.lock().unwrap();
        let Ok(mut st) = conn.prepare_cached("SELECT id, path, name, host, added_at FROM proj ORDER BY added_at") else { return vec![] };
        st.query_map([], |r| {
            let host: String = r.get(3)?;
            Ok(ProjectRow {
                id: r.get(0)?,
                path: r.get(1)?,
                name: r.get(2)?,
                host: Some(host).filter(|h| !h.is_empty()),
                added_at: r.get(4)?,
            })
        })
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
    }

    /// 项目的关联目录（比如前后端分开放的两个仓库），开任务时用 --add-dir 一起带上
    pub fn project_dirs(&self, project: &str) -> Vec<String> {
        let conn = self.conn.lock().unwrap();
        let Ok(mut st) = conn.prepare_cached("SELECT path FROM project_dir WHERE project=?1 ORDER BY pos") else { return vec![] };
        st.query_map(params![project], |r| r.get(0)).map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    pub fn set_project_dirs(&self, project: &str, dirs: &[String]) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM project_dir WHERE project=?1", params![project])?;
        for (i, d) in dirs.iter().map(|d| d.trim().trim_end_matches('/')).filter(|d| !d.is_empty()).enumerate() {
            tx.execute("INSERT OR IGNORE INTO project_dir(project, path, pos) VALUES(?1, ?2, ?3)", params![project, d, i as i64])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn project(&self, id: &str) -> Option<ProjectRow> {
        self.projects().into_iter().find(|p| p.id == id)
    }

    /// 任务在哪个目录里跑：自己指定的，没有就是项目的
    pub fn dir_of(&self, t: &Task) -> String {
        t.cwd.clone().or_else(|| self.project(&t.project).map(|p| p.path)).unwrap_or_default()
    }

    pub fn hosts(&self) -> Vec<crate::models::Host> {
        let conn = self.conn.lock().unwrap();
        let Ok(mut st) = conn.prepare_cached("SELECT data FROM host ORDER BY added_at") else { return vec![] };
        st.query_map([], |r| r.get::<_, String>(0))
            .map(|rows| rows.flatten().filter_map(|d| serde_json::from_str(&d).ok()).collect())
            .unwrap_or_default()
    }

    pub fn host(&self, id: &str) -> Option<crate::models::Host> {
        self.hosts().into_iter().find(|h| h.id == id)
    }

    pub fn save_host(&self, h: &crate::models::Host) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO host(id, data, added_at) VALUES(?1, ?2, ?3) ON CONFLICT(id) DO UPDATE SET data=excluded.data",
            params![h.id, serde_json::to_string(h)?, crate::now_ms()],
        )?;
        Ok(())
    }

    /// 去掉远程机器和它的模型；那台机器上的项目留着，只是暂时开不了新任务
    pub fn remove_host(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM host WHERE id=?1", params![id])?;
        conn.execute("DELETE FROM model WHERE host=?1", params![id])?;
        Ok(())
    }

    /// 新建本机项目。没给目录就在 ~/.yolo/ade 下按名字建一个（重名加 -2、-3），返回项目目录。
    pub fn create_project(&self, name: &str, dir: Option<&str>) -> Result<String> {
        let name = if name.trim().is_empty() { "未命名" } else { name.trim() };
        let path = match dir.map(str::trim).filter(|d| !d.is_empty()) {
            Some(d) => d.trim_end_matches('/').to_string(),
            None => self.free_path(&workspace_root().to_string_lossy(), name, |p| std::path::Path::new(p).exists()),
        };
        // 同一个文件夹可以建好几个项目（比如按需求分开组织任务），各管各的任务
        std::fs::create_dir_all(&path)?;
        self.add_project(&path, name, None)
    }

    /// 在 root 下给项目名找一个没被占的目录
    pub fn free_path(&self, root: &str, name: &str, exists: impl Fn(&str) -> bool) -> String {
        let base = dir_name(name);
        let taken = self.projects();
        (1..)
            .map(|n| format!("{}/{}", root.trim_end_matches('/'), if n == 1 { base.clone() } else { format!("{base}-{n}") }))
            .find(|p| !exists(p) && !taken.iter().any(|t| &t.path == p))
            .unwrap()
    }

    pub fn add_task(&self, t: &Task) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO task(id, project, cli, title, created_at, host, cwd, parent, role, model, effort) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                t.id,
                t.project,
                t.cli,
                t.title,
                t.created_at,
                t.host.as_deref().unwrap_or(""),
                t.cwd.as_deref().unwrap_or(""),
                t.parent.as_deref().unwrap_or(""),
                t.role.as_deref().unwrap_or(""),
                t.model.as_deref().unwrap_or(""),
                t.effort.as_deref().unwrap_or("")
            ],
        )?;
        Ok(())
    }

    /// 新的在前
    pub fn set_task_archived(&self, id: &str, archived: bool) -> Result<()> {
        self.conn.lock().unwrap().execute("UPDATE task SET archived = ?2 WHERE id = ?1", params![id, archived as i64])?;
        Ok(())
    }

    /// 换厂商接着做：原任务派出去的人一次改挂到新任务下
    pub fn move_children(&self, from: &str, to: &str) -> Result<usize> {
        Ok(self.conn.lock().unwrap().execute("UPDATE task SET parent = ?2 WHERE parent = ?1", params![from, to])?)
    }

    /// 移到另一个项目：连同它派出去的人（不管隔几层、在不在回收站）。只换归属，活还在原来的目录里干——
    /// 各家的对话记录都跟着目录走，换了目录就接不上。返回一共动了哪几个
    pub fn move_task(&self, id: &str, to: &str) -> Result<Vec<String>> {
        let (all, rows) = (self.all_tasks(), self.projects());
        let mut ids = vec![id.to_string()];
        let mut i = 0;
        while i < ids.len() {
            ids.extend(all.iter().filter(|t| t.parent.as_deref() == Some(ids[i].as_str()) && !ids.contains(&t.id)).map(|t| t.id.clone()).collect::<Vec<_>>());
            i += 1;
        }
        let path = |p: &str| rows.iter().find(|r| r.id == p).map(|r| r.path.clone());
        let home = path(to).unwrap_or_default();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        for t in all.iter().filter(|t| ids.contains(&t.id)) {
            let cwd = t.cwd.clone().or_else(|| path(&t.project)).unwrap_or_default();
            // 搬回原来的项目：和没搬过一样
            let cwd = if cwd == home && t.host.is_none() { String::new() } else { cwd };
            tx.execute("UPDATE task SET project = ?2, cwd = ?3 WHERE id = ?1", params![t.id, to, cwd])?;
        }
        tx.commit()?;
        Ok(ids)
    }

    pub fn rename_task(&self, id: &str, title: &str) -> Result<()> {
        self.conn.lock().unwrap().execute("UPDATE task SET title = ?2 WHERE id = ?1", params![id, title])?;
        Ok(())
    }

    /// 从 ADE 里删掉这个任务（模型自己的对话记录不动）；它派出去的子任务一起删
    pub fn remove_task(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        // 进回收站：连同它派出去的子任务，记同一个时间（恢复时一起回来）
        conn.execute("UPDATE task SET deleted_at = ?2 WHERE (id = ?1 OR parent = ?1) AND deleted_at = 0", params![id, crate::now_ms()])?;
        Ok(())
    }

    /// 回收站里的主任务（最近删的在前）：(任务, 删的时间)
    pub fn trash(&self) -> Vec<(Task, i64)> {
        let conn = self.conn.lock().unwrap();
        let del: std::collections::HashMap<String, i64> = conn
            .prepare("SELECT id, deleted_at FROM task WHERE deleted_at > 0")
            .and_then(|mut st| st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).map(|r| r.flatten().collect()))
            .unwrap_or_default();
        drop(conn);
        let mut out: Vec<(Task, i64)> = self.all_tasks().into_iter().filter_map(|t| del.get(&t.id).map(|d| (t, *d))).filter(|(t, d)| t.parent.as_ref().is_none_or(|p| !del.get(p).is_some_and(|pd| pd == d))).collect();
        out.sort_by_key(|(_, d)| -d);
        out
    }

    /// 从回收站拿回来（一起删的子任务也回来）
    pub fn restore_task(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let at: i64 = conn.query_row("SELECT deleted_at FROM task WHERE id = ?1", params![id], |r| r.get(0)).unwrap_or(0);
        if at > 0 {
            conn.execute("UPDATE task SET deleted_at = 0 WHERE id = ?1 OR (parent = ?1 AND deleted_at = ?2)", params![id, at])?;
        }
        Ok(())
    }

    /// 真删：回收站里点「彻底删除」，或者放满 7 天
    pub fn purge_task(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM tags WHERE conv = ?1 OR conv IN (SELECT id FROM task WHERE parent = ?1 AND deleted_at > 0)", params![id]).ok();
        conn.execute("DELETE FROM task WHERE (id = ?1 OR parent = ?1) AND deleted_at > 0", params![id])?;
        Ok(())
    }

    /// 回收站里放了超过 keep 毫秒的，真删
    pub fn purge_trash(&self, keep: i64) -> usize {
        let cut = crate::now_ms() - keep;
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM tags WHERE conv IN (SELECT id FROM task WHERE deleted_at > 0 AND deleted_at < ?1)", params![cut]).ok();
        conn.execute("DELETE FROM task WHERE deleted_at > 0 AND deleted_at < ?1", params![cut]).unwrap_or(0)
    }

    /// 任务中途换型号、档位（下次启动、接回时也用这个）
    pub fn set_task_spec(&self, id: &str, model: Option<&str>, effort: Option<&str>) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE task SET model = ?2, effort = ?3 WHERE id = ?1",
            params![id, model.unwrap_or(""), effort.unwrap_or("")],
        )?;
        Ok(())
    }

    /// 没删的任务（回收站里的不算）
    pub fn tasks(&self) -> Vec<Task> {
        self.task_rows("WHERE deleted_at = 0")
    }

    fn all_tasks(&self) -> Vec<Task> {
        self.task_rows("")
    }

    fn task_rows(&self, filter: &str) -> Vec<Task> {
        let conn = self.conn.lock().unwrap();
        let Ok(mut st) = conn.prepare_cached(&format!("SELECT id, project, cli, title, created_at, host, cwd, parent, role, model, effort, archived FROM task {filter} ORDER BY created_at DESC")) else { return vec![] };
        let opt = |s: String| Some(s).filter(|s| !s.is_empty());
        st.query_map([], |r| {
            Ok(Task {
                id: r.get(0)?,
                project: r.get(1)?,
                cli: r.get(2)?,
                title: r.get(3)?,
                created_at: r.get(4)?,
                host: opt(r.get(5)?),
                cwd: opt(r.get(6)?),
                parent: opt(r.get(7)?),
                role: opt(r.get(8)?),
                model: opt(r.get(9)?),
                effort: opt(r.get(10)?),
                archived: r.get::<_, i64>(11)? != 0,
            })
        })
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    /// 新加一个项目，返回它的 id
    pub fn add_project(&self, path: &str, name: &str, host: Option<&str>) -> Result<String> {
        let conn = self.conn.lock().unwrap();
        let n: i64 = conn.query_row("SELECT count(*) FROM proj", [], |r| r.get(0))?;
        let id = format!("p{:x}{n}", crate::now_ms());
        conn.execute(
            "INSERT INTO proj(id, path, name, added_at, host) VALUES(?1, ?2, ?3, ?4, ?5)",
            params![id, path.trim_end_matches('/'), name.trim(), crate::now_ms(), host.unwrap_or("")],
        )?;
        Ok(id)
    }

    /// 只是不在 ADE 里显示，目录、文件和模型自己的会话记录都不动。
    pub fn remove_project(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM proj WHERE id=?1", params![id])?;
        conn.execute("DELETE FROM task WHERE project=?1", params![id])?;
        conn.execute("DELETE FROM project_dir WHERE project=?1", params![id])?;
        Ok(())
    }

    pub fn rename_project(&self, id: &str, name: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("UPDATE proj SET name=?2 WHERE id=?1", params![id, name.trim()])?;
        Ok(())
    }

    /// 导入过的本机模型，按导入时 CLIS 的顺序
    pub fn models(&self) -> Vec<crate::models::LocalModel> {
        let conn = self.conn.lock().unwrap();
        let Ok(mut st) = conn.prepare_cached("SELECT data FROM model ORDER BY imported_at, rowid") else { return vec![] };
        st.query_map([], |r| r.get::<_, String>(0))
            .map(|rows| rows.flatten().filter_map(|d| serde_json::from_str(&d).ok()).collect())
            .unwrap_or_default()
    }

    /// 按机器整体替换：重新检测时那台机器上没装的会被去掉
    pub fn save_models(&self, host: Option<&str>, models: &[crate::models::LocalModel]) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM model WHERE host=?1", params![host.unwrap_or("")])?;
        let now = crate::now_ms();
        for m in models {
            tx.execute(
                "INSERT OR REPLACE INTO model(id, data, imported_at, host) VALUES(?1, ?2, ?3, ?4)",
                params![m.id, serde_json::to_string(m)?, now, host.unwrap_or("")],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn setting(&self, key: &str) -> Option<String> {
        let conn = self.conn.lock().unwrap();
        conn.query_row("SELECT value FROM setting WHERE key=?1", params![key], |r| r.get(0)).ok()
    }

    /// 以某个前缀开头的设置：(去掉前缀的 key, value)
    pub fn settings_with_prefix(&self, prefix: &str) -> Vec<(String, String)> {
        let conn = self.conn.lock().unwrap();
        let Ok(mut st) = conn.prepare_cached("SELECT key, value FROM setting WHERE key >= ?1 AND key < ?2") else { return vec![] };
        st.query_map(params![prefix, format!("{prefix}\u{10FFFF}")], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map(|rows| rows.flatten().map(|(k, v)| (k[prefix.len()..].to_string(), v)).collect())
            .unwrap_or_default()
    }

    /// 从打开到现在这个库改过多少行：没变就是没人写过（不用查表）
    pub fn writes(&self) -> u64 {
        self.conn.lock().unwrap().total_changes() as u64
    }

    pub fn remove_setting(&self, key: &str) -> Result<()> {
        self.conn.lock().unwrap().execute("DELETE FROM setting WHERE key = ?1", params![key])?;
        Ok(())
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO setting(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_round_trip() {
        let s = Store::in_memory().unwrap();
        s.set_tags("c1", &["排查".into(), " 飞书 ".into(), "".into()]).unwrap();
        assert_eq!(s.tags("c1"), vec!["排查".to_string(), "飞书".to_string()]);
        s.set_tags("c1", &[]).unwrap();
        assert!(s.tags("c1").is_empty());
    }

    #[test]
    fn projects_add_rename_remove() {
        let s = Store::in_memory().unwrap();
        assert!(s.projects().is_empty());
        let a = s.add_project("/a/", "a", None).unwrap();
        // 同一个目录可以再建一个项目，各是各的
        let b = s.add_project("/a", "同目录的另一个", None).unwrap();
        assert_ne!(a, b);
        s.rename_project(&a, "风控").unwrap();
        let p = s.project(&a).unwrap();
        assert_eq!((p.id, p.path, p.name, p.host), (a.clone(), "/a".into(), "风控".into(), None));
        assert!(p.added_at > 0);
        assert_eq!(s.project(&b).unwrap().path, "/a");
        let r = s.add_project("/Users/r/.yolo/ade/x", "远程", Some("mini")).unwrap();
        assert_eq!(s.project(&r).unwrap().host.as_deref(), Some("mini"));
        assert_eq!(s.free_path("/Users/r/.yolo/ade", "x", |_| false), "/Users/r/.yolo/ade/x-2");
        s.set_project_dirs(&a, &["/code/web/".into(), "/code/server".into(), "".into()]).unwrap();
        assert_eq!(s.project_dirs(&a), vec!["/code/web".to_string(), "/code/server".to_string()]);
        assert!(s.project_dirs(&b).is_empty());
        for id in [&a, &b, &r] {
            s.remove_project(id).unwrap();
        }
        assert!(s.projects().is_empty());
    }

    #[test]
    fn migrates_projects_keyed_by_path() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE project(path TEXT PRIMARY KEY, name TEXT NOT NULL, added_at INTEGER NOT NULL, host TEXT NOT NULL DEFAULT '');
             INSERT INTO project VALUES('/old', '老项目', 1, '');",
        )
        .unwrap();
        migrate(&conn).unwrap();
        migrate(&conn).unwrap();
        let s = Store { conn: Mutex::new(conn) };
        assert_eq!(s.projects(), vec![ProjectRow { id: "/old".into(), path: "/old".into(), name: "老项目".into(), host: None, added_at: 1 }]);
    }

    #[test]
    fn moving_a_task_keeps_its_directory_and_takes_its_team() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        conn.execute_batch("INSERT INTO proj(id, path, name, added_at) VALUES('a', '/a', 'A', 1), ('b', '/b', 'B', 2), ('c', '/c', 'C', 3);").unwrap();
        let s = Store { conn: Mutex::new(conn) };
        let add = |id: &str, parent: Option<&str>| s.add_task(&Task { id: id.into(), project: "a".into(), cli: "claude".into(), parent: parent.map(Into::into), ..Default::default() }).unwrap();
        add("m", None); add("k", Some("m")); add("h", Some("k")); add("other", None);
        s.remove_task("k").unwrap();
        let mut moved = s.move_task("m", "b").unwrap();
        moved.sort();
        assert_eq!(moved, ["h", "k", "m"]);
        let at = |id: &str| s.all_tasks().into_iter().find(|t| t.id == id).map(|t| (t.project, t.cwd)).unwrap();
        for id in ["m", "k", "h"] { assert_eq!(at(id), ("b".into(), Some("/a".into())), "{id}"); }
        assert_eq!(at("other"), ("a".into(), None));
        // 再搬一次，目录还是最初那个；搬回去就和没搬过一样
        s.move_task("m", "c").unwrap();
        assert_eq!(at("m"), ("c".into(), Some("/a".into())));
        s.move_task("m", "a").unwrap();
        assert_eq!(at("h"), ("a".into(), None));
    }

    #[test]
    fn project_without_dir_goes_to_workspace() {
        assert_eq!(dir_name(" ../风控/看板 "), "-风控-看板");
        assert_eq!(dir_name("  "), "未命名");
        let tmp = std::env::temp_dir().join(format!("yade-test-{}", crate::now_ms()));
        let s = Store::in_memory().unwrap();
        let p = s.create_project("测试", Some(tmp.to_str().unwrap())).unwrap();
        assert!(std::path::Path::new(&s.project(&p).unwrap().path).is_dir());
        s.add_task(&Task { id: "t1".into(), project: p.clone(), cli: "codex".into(), title: "看一下".into(), created_at: 1, ..Default::default() }).unwrap();
        let child = Task {
            id: "t2".into(),
            project: p.clone(),
            cli: "agy".into(),
            title: "远程".into(),
            created_at: 2,
            host: Some("mini".into()),
            cwd: Some("/Users/r/handoff/app".into()),
            parent: Some("t1".into()),
            role: Some("测试".into()),
            model: Some("gemini-x".into()),
            effort: Some("high".into()),
            archived: false,
        };
        s.add_task(&child).unwrap();
        s.set_task_archived("t2", true).unwrap();
        s.rename_task("t2", "改了名").unwrap();
        let t2 = s.tasks().into_iter().find(|t| t.id == "t2").unwrap();
        assert!(t2.archived && t2.title == "改了名");
        s.set_task_archived("t2", false).unwrap();
        s.rename_task("t2", "远程").unwrap();
        assert_eq!(s.tasks()[0], child);
        assert_eq!(s.tasks()[1].cwd, None);
        s.remove_project(&p).unwrap();
        assert!(s.tasks().is_empty());
        std::fs::remove_dir_all(tmp).ok();
    }

    #[test]
    fn settings() {
        let s = Store::in_memory().unwrap();
        assert_eq!(s.setting("theme"), None);
        s.set_setting("theme", "dark").unwrap();
        s.set_setting("theme", "light").unwrap();
        assert_eq!(s.setting("theme").as_deref(), Some("light"));
    }

    #[test]
    fn deleted_tasks_go_to_trash_and_come_back() {
        let s = Store::in_memory().unwrap();
        let t = |id: &str, parent: Option<&str>| Task { id: id.into(), project: "p".into(), cli: "claude".into(), title: id.into(), parent: parent.map(Into::into), ..Default::default() };
        s.add_task(&t("a", None)).unwrap();
        s.add_task(&t("a1", Some("a"))).unwrap();
        s.add_task(&t("b", None)).unwrap();
        s.remove_task("a").unwrap();
        assert_eq!(s.tasks().iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), vec!["b"]);
        assert_eq!(s.trash().iter().map(|(t, _)| t.id.as_str()).collect::<Vec<_>>(), vec!["a"]);
        s.restore_task("a").unwrap();
        assert_eq!(s.tasks().len(), 3);
        s.remove_task("b").unwrap();
        assert_eq!(s.purge_trash(7 * 86_400_000), 0);
        assert_eq!(s.purge_trash(-1), 1);
        assert!(s.trash().is_empty());
    }
}
