use super::{
    storage::{Store, IO},
    Desktop, Result, State,
};
use bridge::Summary;
use serde::{Deserialize, Serialize};

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Query {
    view: String,
    since: i64,
    search: String,
    offset: u32,
    snapshot: Option<i64>,
}

// The last two sums cover the same requests so missing cache counts never count as misses.
type UsageGroup = (
    String,
    i64,
    Option<i64>,
    Option<i64>,
    i64,
    Option<i64>, // Estimated cost in millionths of a cent
    i64,         // Requests with a known cost
    Option<i64>,
    Option<i64>,
);

#[derive(Default, Serialize)]
pub struct Metrics {
    pub rows: Vec<Summary>,
    more: bool,
    snapshot: Option<i64>,
    today: (i64, i64, i64),
    minutes: Vec<(i64, i64, i64)>,
    groups: Vec<UsageGroup>,
    totals: Option<UsageGroup>,
}

impl Store {
    pub fn metrics(&self, q: &Query) -> Result<Metrics> {
        let now = chrono::Utc::now().timestamp_millis();
        let cutoff = now - 604800000;
        let mut result = Metrics::default();
        let dashboard = q.view == "dashboard";
        let since = if dashboard {
            cutoff
        } else {
            q.since.max(cutoff)
        };
        let filter = if q.search.is_empty() {
            "FROM requests r WHERE r.at >= ?1"
        } else {
            "FROM requests r LEFT JOIN accounts a ON a.id=r.account WHERE r.at >= ?1 AND
             instr(lower(coalesce(a.label,'') || ' ' || r.account || ' ' || r.outcome || ' ' || r.model || ' ' || r.id ||
             CASE WHEN r.test THEN ' test' ELSE '' END),lower(?2)) > 0"
        };
        let mut args: Vec<&dyn rusqlite::ToSql> = vec![&since];
        if !q.search.is_empty() {
            args.push(&q.search);
        }
        let group = match q.view.as_str() {
            "account" => "r.account",
            "model" => "r.model",
            "day" => "date(r.at/1000,'unixepoch','localtime')",
            "" | "logs" | "dashboard" => "",
            _ => return Err("invalid_settings"),
        };
        if !group.is_empty() {
            // Standard text rates in cents per million tokens (input, cached, output).
            // Apply the long-context rates per request before combining models or days.
            // SQLite total avoids integer overflow. Only return exact JavaScript integers.
            let total = |value: &str| {
                format!("CASE WHEN count({value})>0 AND total({value}) <= 9007199254740991 THEN CAST(total({value}) AS INTEGER) END")
            };
            let mut stmt = self
                .db
                .prepare(&format!(
                    "WITH rates(model, fresh, hit, generated) AS (VALUES
                        ('gpt-6.2-sol', 200, 10, 1000),
                        ('gpt-6.2-astra', 800, 40, 4000),
                        ('gpt-6-luna', 10, 1, 50)
                    ), priced AS (
                        SELECT r.*, CASE WHEN r.cached_input BETWEEN 0 AND r.input AND r.output >= 0 THEN
                            ((r.input - r.cached_input) * fresh + r.cached_input * hit)
                                * CASE WHEN r.input > 272000 THEN 2 ELSE 1 END
                            + r.output * CASE WHEN r.input > 272000 THEN generated * 3 / 2 ELSE generated END
                        END AS cost
                        FROM (SELECT r.* {filter}) r LEFT JOIN rates USING(model)
                    )
                    SELECT CASE WHEN grand THEN '' ELSE {group} END, count(*), {input}, {output},
                        sum(r.input IS NULL OR r.output IS NULL), {cost},
                        count(r.cost),
                        {cached}, {eligible}
                    FROM priced r CROSS JOIN (SELECT 0 AS grand UNION ALL SELECT 1)
                    GROUP BY grand,1 ORDER BY grand, max(r.at) DESC",
                    input=total("r.input"),output=total("r.output"),cost=total("r.cost"),
                    cached=total("r.cached_input"),eligible=total("CASE WHEN r.cached_input IS NOT NULL THEN r.input END")
                ))
                .map_err(|_| IO)?;
            result.groups = stmt
                .query_map(args.as_slice(), |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                    ))
                })
                .map_err(|_| IO)?
                .collect::<rusqlite::Result<_>>()
                .map_err(|_| IO)?;
            // Compute the grand total before replacing unsafe group totals with null.
            result.totals = result.groups.pop();
            return Ok(result);
        }
        let limit = if dashboard { 5 } else { 101 };
        // Requests are inserted on completion. An older start time can arrive on any page.
        let boundary = if dashboard {
            ""
        } else {
            result.snapshot = Some(match q.snapshot {
                Some(id) => id,
                None => self
                    .db
                    .query_row("SELECT coalesce(max(rowid),0) FROM requests", [], |r| {
                        r.get(0)
                    })
                    .map_err(|_| IO)?,
            });
            args.push(&result.snapshot);
            "AND r.rowid <= ?"
        };
        args.extend([&limit as &dyn rusqlite::ToSql, &q.offset]);
        let mut stmt = self.db.prepare(&format!("SELECT r.id,r.at,r.account,r.model,r.outcome,r.ms,r.first_ms,r.input,r.output,r.test,r.cached_input,
            EXISTS(SELECT 1 FROM request_errors WHERE request_id=r.id),
            EXISTS(SELECT 1 FROM request_successes WHERE request_id=r.id)
            {filter} {boundary} ORDER BY r.at DESC, r.rowid DESC LIMIT ? OFFSET ?")).map_err(|_| IO)?;
        result.rows = stmt
            .query_map(args.as_slice(), |r| {
                Ok(Summary {
                    id: r.get(0)?,
                    at: r.get(1)?,
                    account: r.get(2)?,
                    model: r.get(3)?,
                    outcome: r.get(4)?,
                    ms: r.get(5)?,
                    first_ms: r.get(6)?,
                    input: r.get(7)?,
                    output: r.get(8)?,
                    test: r.get(9)?,
                    cached_input: r.get(10)?,
                    has_upstream_error: r.get(11)?,
                    upstream_error: None,
                    has_success: r.get(12)?,
                    success: None,
                })
            })
            .map_err(|_| IO)?
            .collect::<rusqlite::Result<_>>()
            .map_err(|_| IO)?;
        result.more = result.rows.len() > 100;
        result.rows.truncate(100);
        if dashboard {
            result.today = self.db.query_row("SELECT count(*), coalesce(sum(outcome='ok'),0), coalesce(sum(ms),0) FROM requests WHERE at>=?",
                [q.since.max(cutoff)],|r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(|_| IO)?;
            let mut stmt = self
                .db
                .prepare("SELECT at/60000, count(*), sum(ms) FROM requests WHERE at>=? GROUP BY 1")
                .map_err(|_| IO)?;
            result.minutes = stmt
                .query_map([(now / 60000 - 59) * 60000], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .map_err(|_| IO)?
                .collect::<rusqlite::Result<_>>()
                .map_err(|_| IO)?;
        }
        Ok(result)
    }
}

#[tauri::command]
pub async fn metrics(d: State<'_, Desktop>, query: Query) -> Result<Metrics> {
    let store = d.store.lock().unwrap();
    store.prune()?;
    store.metrics(&query)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_handshake_codes_are_visible_and_searchable_after_restart() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path().into()).unwrap();
        let raw = "HTTP 403\nprivate\n\nHTTP 401\n{\"error\":{\"code\":\"token_revoked\"}}";
        for outcome in ["handshake", "ok"] {
            s.record(&Summary {
                id: outcome.into(),
                at: chrono::Utc::now().timestamp_millis(),
                outcome: outcome.into(),
                upstream_error: Some(raw.into()),
                ..Default::default()
            })
            .unwrap();
        }
        drop(s);
        let s = Store::open(dir.path().into()).unwrap();
        let rows = s
            .metrics(&Query {
                search: "token_revoked".into(),
                ..Default::default()
            })
            .unwrap()
            .rows;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].outcome, "HTTP 401 token_revoked");
        assert!(rows[0].has_upstream_error);
        assert!(rows[0].upstream_error.is_none());
        assert_eq!(s.upstream_error(&rows[0].id).unwrap(), raw);
    }

    #[test]
    fn legacy_requests_do_not_dilute_cache_hit_rate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join(".smarter-gpt"), b"Smarter GPT data v1").unwrap();
        let db = rusqlite::Connection::open(path.join("smarter-gpt.db")).unwrap();
        db.execute_batch(include_str!("../migrations/001_init.sql"))
            .unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        db.execute(
            "INSERT INTO requests VALUES('legacy',?,'a','m','ok',1,1,900,2,0)",
            [now],
        )
        .unwrap();
        drop(db);
        let s = Store::open(path.clone()).unwrap();
        for (id, input, cached) in [("hit", 80, 75), ("miss", 20, 0)] {
            s.record(&Summary {
                id: id.into(),
                at: now,
                account: "a".into(),
                model: "m".into(),
                input: Some(input),
                output: Some(2),
                cached_input: Some(cached),
                ..Default::default()
            })
            .unwrap();
        }
        drop(s);
        let s = Store::open(path).unwrap();
        let rows = s.metrics(&Query::default()).unwrap().rows;
        assert_eq!(rows[0].cached_input, Some(0));
        assert_eq!(rows[1].cached_input, Some(75));
        assert_eq!(rows[2].cached_input, None);
        for view in ["model", "account", "day"] {
            let q = Query {
                view: view.into(),
                ..Default::default()
            };
            let groups = s.metrics(&q).unwrap().groups;
            assert_eq!(groups[0].2, Some(1000));
            assert_eq!(groups[0].7, Some(75));
            assert_eq!(groups[0].8, Some(100));
            assert_eq!(groups[0].5, None);
        }
    }
    #[test]
    fn cost_overflow_is_independent_of_grouping() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path().into()).unwrap();
        s.db.execute(
            "WITH RECURSIVE ids(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM ids WHERE i<600)
            INSERT INTO requests(id,at,account,model,outcome,ms,input,cached_input,output,test)
            SELECT i,?,i%2,'gpt-6.2-astra','ok',1,2147483647,0,2147483647,0 FROM ids",
            [chrono::Utc::now().timestamp_millis()],
        )
        .unwrap();
        for view in ["account", "model", "day"] {
            let metrics = s
                .metrics(&Query {
                    view: view.into(),
                    ..Default::default()
                })
                .unwrap();
            if view == "account" {
                assert!(metrics.groups.iter().all(|g| g.5.is_some()));
            }
            let totals = metrics.totals.unwrap();
            assert_eq!((totals.5, totals.6), (None, 600));
        }
    }
    #[test]
    fn oversized_usage_does_not_break_totals() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path().into()).unwrap();
        let q = Query {
            view: "model".into(),
            ..Default::default()
        };
        for (id, output) in [("bad", i64::MAX), ("good", 1)] {
            s.record(&Summary {
                id: id.into(),
                at: chrono::Utc::now().timestamp_millis(),
                model: "gpt-6.2-sol".into(),
                input: Some(10),
                cached_input: Some(0),
                output: Some(output),
                ..Default::default()
            })
            .unwrap();
        }
        let check = |s: &Store| {
            let g = s.metrics(&q).unwrap().groups.remove(0);
            assert_eq!((g.3, g.4, g.5, g.6), (Some(1), 1, Some(3000), 1));
        };
        check(&s);
        s.db.execute("UPDATE requests SET output=? WHERE id='bad'", [i64::MAX])
            .unwrap();
        drop(s);
        check(&Store::open(dir.path().into()).unwrap());
    }
    #[test]
    fn estimates_apply_model_and_context_rates_before_grouping() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path().into()).unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        for (i, (model, input, cached, output)) in [
            ("gpt-6.2-sol", 272000, Some(271999), Some(1)),
            ("gpt-6.2-astra", 272001, Some(272000), Some(1)),
            ("gpt-6-luna", 101, Some(100), Some(2)),
            ("gpt-6-luna", 272001, Some(0), Some(2)),
            ("unknown", 50, Some(0), Some(0)),
            ("gpt-6-luna", 50, None, Some(0)),
            ("gpt-6-luna", 50, Some(0), None),
        ]
        .into_iter()
        .enumerate()
        {
            s.record(&Summary {
                id: i.to_string(),
                at: now,
                account: "a".into(),
                model: model.into(),
                input: Some(input),
                cached_input: cached,
                output,
                ..Default::default()
            })
            .unwrap();
        }
        let sol = 200 + 271999 * 10 + 1000;
        let astra = 1600 + 272000 * 80 + 6000;
        let luna = 10 + 100 + 100 + 272001 * 20 + 150;
        for view in ["account", "day"] {
            let groups = s
                .metrics(&Query {
                    view: view.into(),
                    ..Default::default()
                })
                .unwrap()
                .groups;
            assert_eq!(groups.len(), 1);
            assert_eq!(groups[0].5, Some(sol + astra + luna));
            assert_eq!(groups[0].6, 4);
        }
        let groups = s
            .metrics(&Query {
                view: "model".into(),
                search: "luna".into(),
                ..Default::default()
            })
            .unwrap()
            .groups;
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].5, Some(luna));
        assert_eq!(groups[0].6, 2);
    }

    #[test]
    fn later_completions_do_not_shift_pages() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path().into()).unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        let record = |id: i64, at| {
            s.record(&Summary {
                id: id.to_string(),
                model: "m".into(),
                at,
                ..Default::default()
            })
            .unwrap()
        };
        for i in 0..105 {
            record(i, now);
        }
        let first = s.metrics(&Query::default()).unwrap();
        assert_eq!(first.rows[99].id, "5");
        let snapshot = serde_json::to_value(first).unwrap()["snapshot"].clone();
        record(105, now + 1);
        record(106, now);
        record(107, now - 1);
        let query = serde_json::from_value(
            serde_json::json!({"view":"logs","search":"m","offset":100,"snapshot":snapshot}),
        )
        .unwrap();
        let page = s.metrics(&query).unwrap();
        assert_eq!(
            page.rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["4", "3", "2", "1", "0"]
        );
        assert_eq!(s.metrics(&Query::default()).unwrap().rows[0].id, "105");
    }
    #[test]
    fn usage_filter_handles_renamed_accounts_and_missing_counts() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path().into()).unwrap();
        let id = s
            .add(serde_json::json!({"access_token":"test"}), None)
            .unwrap();
        s.edit(&id, "Team_50%", true, 1).unwrap();
        let at = chrono::Utc::now().timestamp_millis();
        s.record(&Summary {
            id: "new".into(),
            account: id.clone(),
            at,
            output: Some(0),
            ..Default::default()
        })
        .unwrap();
        let mut q = Query {
            view: "account".into(),
            search: "team_50%".into(),
            ..Default::default()
        };
        assert_eq!(
            s.metrics(&q).unwrap().groups,
            vec![(id.clone(), 1, None, Some(0), 1, None, 0, None, None)]
        );
        for len in [6, 8, id.len()] {
            q.search = id[..len].to_owned();
            assert_eq!(s.metrics(&q).unwrap().groups.len(), 1);
        }
        q.search = "Team%50".into();
        assert!(s.metrics(&q).unwrap().groups.is_empty());
        s.remove(&id).unwrap();
        q.search = id.clone();
        assert_eq!(s.metrics(&q).unwrap().groups.len(), 1);
        q.search = id[..6].to_string();
        assert_eq!(s.metrics(&q).unwrap().groups.len(), 1);
        q.since = at + 1;
        assert!(s.metrics(&q).unwrap().groups.is_empty());
    }
    #[test]
    fn grouping_and_search_cover_all_pages() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path().into()).unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        for i in 0..105 {
            s.record(&Summary {
                id: i.to_string(),
                model: "Demo".into(),
                ms: 10,
                at: now,
                outcome: "ok".into(),
                input: Some(4),
                ..Default::default()
            })
            .unwrap();
        }
        let mut query = Query {
            search: "DEMO".into(),
            ..Default::default()
        };
        assert!(s.metrics(&query).unwrap().more);
        query.offset = 100;
        let last = s.metrics(&query).unwrap();
        assert_eq!(last.rows.len(), 5);
        assert!(!last.more);
        query.view = "model".into();
        assert_eq!(
            s.metrics(&query).unwrap().groups,
            vec![(
                "Demo".into(),
                105,
                Some(420),
                None,
                105,
                None,
                0,
                None,
                None
            )]
        );
        query.search = "missing".into();
        assert!(s.metrics(&query).unwrap().groups.is_empty());
        let dash = s
            .metrics(&Query {
                view: "dashboard".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(dash.today, (105, 105, 1050));
        assert_eq!(dash.rows.len(), 5);
        assert_eq!(dash.minutes, vec![(now / 60000, 105, 1050)]);
    }
}
