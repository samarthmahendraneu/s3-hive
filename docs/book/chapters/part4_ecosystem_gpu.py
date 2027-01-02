"""
Part IV (Chapters 13 to 14) & Part V Appendices (A to D) for:
"Designing Bio-Distributed Object Storage: Inside S3-Hive"
"""

from book_schema import (
    analogy,
    bullets,
    clever,
    code,
    eq,
    fig,
    h2,
    h3,
    note,
    p,
    table,
    warning,
)


def chapter_13() -> dict:
    return {
        "part": 4,
        "part_title": "Ecosystem Compatibility, Folder Sync & Native GPU Craft",
        "part_subtitle": (
            "Dropbox-style conflict-free folder mirroring, authentic AWS S3 XML "
            "compatibility, and 60fps Apple Metal interfaces in pure Rust."
        ),
        "part_plate": "assets/plate_folder_sync_p2p.jpg",
        "number": 13,
        "title": "The Three-Way Detective: Bidirectional Local Folder Sync",
        "epigraph": (
            "Distributed file synchronization is easy right up until the moment "
            "someone deletes a file on Tuesday, boards a plane on Wednesday, and "
            "edits the same file offline over Greenland.",
            "S3-Hive Engineering Notes",
        ),
        "summary": (
            "Object storage APIs are great for backups and server code, but most "
            "people spend their real day inside Finder and ordinary folders on "
            "their laptop. This chapter walks through S3-Hive's bidirectional "
            "folder sync engine (`FolderSyncManager`), starting with an everyday "
            "airplane-editing story, showing why simple timestamp comparison "
            "quietly destroys work, and explaining how a three-way BLAKE3 ledger, "
            "atomic file swaps, and filesystem safety filters keep every device "
            "in sync without losing a single byte."
        ),
        "blocks": [
            h2("The Airplane Budget Story: Why File Sync Breaks So Easily"),
            p(
                "Picture an ordinary Friday afternoon. You and your partner share a "
                "synced family folder containing a spreadsheet called `budget.xlsx` "
                "for an upcoming trip. Before you grab your bag and head to the "
                "airport, both your MacBook and the iMac at home hold the exact same "
                "copy of that file."
            ),
            p(
                "Once you're in the air, you flip on Airplane Mode, open `budget.xlsx`, "
                "and spend two quiet hours pricing out train tickets and hotel rooms. "
                "You hit Save and close the lid. Meanwhile, back at home, your partner "
                "sits down at the kitchen iMac, opens the same `budget.xlsx`, adds the "
                "car rental quote and dinner budget, and hits Save too. Their computer "
                "is online, so it happily uploads that updated spreadsheet to the hive."
            ),
            p(
                "Five hours later, your plane lands. You check into your hotel, join "
                "the Wi-Fi, and open your laptop. At that exact second, two genuinely "
                "different versions of `budget.xlsx` exist in the world: your airplane "
                "edits sitting on your laptop's SSD, and your partner's home edits "
                "sitting inside the swarm. What should the sync app do?"
            ),
            p(
                "If it blindly picks whichever file has the newer clock time, one of "
                "you just lost two hours of real work with zero warning. If it picks "
                "the cloud copy unconditionally, your whole flight was wasted. And it "
                "gets even trickier if one of you didn't edit a file at all, but "
                "intentionally *deleted* an old draft while the other device was "
                "asleep. Getting these everyday moments right is what separates a "
                "weekend toy from a folder sync engine you can actually trust with "
                "your family's files."
            ),
            h2("The Timestamp Trap: Why Naive Two-Way Sync Destroys Data"),
            p(
                "Ask a hundred engineers to sketch a Dropbox clone on a whiteboard and "
                "ninety of them will draw the same tempting shortcut: scan the local "
                "folder, list the remote bucket, compare each file's `mtime` "
                "(last-modified timestamp), and copy whichever side looks newer over "
                "the older side. For the first ten minutes of a demo, that two-way "
                "check looks awesome. On day two in the real world, it quietly ruins "
                "people's files."
            ),
            p(
                "Look at the simplest possible failure: you delete `old-tax-draft.pdf` "
                "from your MacBook at breakfast. Five seconds later, a naive two-way "
                "syncer compares your local folder (file missing) against the remote "
                "bucket (file present). Because it has no memory of what *used* to "
                "exist, a deleted local file looks 100% identical to a brand-new "
                "remote upload! So the syncer dutifully downloads `old-tax-draft.pdf` "
                "right back onto your desktop like a haunted boomerang. Flip the rule "
                "around so \"missing always wins,\" and the very first time you hook "
                "up a brand-new laptop with an empty folder, the syncer wipes your "
                "entire family archive from the cloud."
            ),
            p(
                "Filesystem clocks themselves are just as unreliable across mixed "
                "consumer hardware. macOS APFS records timestamps down to the "
                "nanosecond. External exFAT and FAT32 USB drives round every timestamp "
                "to rough two-second steps. Linux containers and dual-boot Windows PCs "
                "routinely drift by seconds or whole hours until NTP snaps the clock "
                "backward. Even unzipping a `.zip` archive restores historical `mtime` "
                "stamps from years ago, making a fresh unpacked edit look \"older\" "
                "than the cloud copy it was meant to replace. And remember our "
                "`budget.xlsx` airplane story: \"newest timestamp wins\" silently "
                "erases whoever stopped typing first."
            ),
            analogy(
                "The Three-Way Detective",
                "Imagine walking into a museum gallery and spotting an empty hook on "
                "the wall while the curator's inventory book still lists a painting "
                "sitting in the vault. A **two-way** observer staring only at the "
                "empty hook and the vault has no way to tell what happened. Did the "
                "museum just buy a new painting for the vault (meaning you should hang "
                "it on the hook)? Or did someone take it off the hook to retire it "
                "(meaning you should remove it from the vault)?\n\n"
                "Now hand a **Three-Way Detective** one extra clue: a Polaroid photo "
                "snapped the last time the gallery and the vault agreed. If the "
                "painting wasn't in the Polaroid, it must be a brand-new acquisition, "
                "so hang it right away. If the painting *was* in the Polaroid and the "
                "vault's copy hasn't changed since the photo was taken, the empty hook "
                "is an intentional removal, so retire the vault copy. And if the "
                "painting was in the Polaroid, vanished from the hook, *and* got "
                "repainted in the vault afterward, we have a conflict where safety "
                "wins: put the repainted canvas back on the wall instead of throwing "
                "away new work. In S3-Hive, that Polaroid is `folder_sync.json`, a "
                "cryptographic BLAKE3 ledger of the last time both sides matched.",
            ),
            p(
                "By ignoring file modification clocks completely and comparing "
                "cryptographic content fingerprints across three states, **Local Now "
                "(`L`)**, **Remote Now (`R`)**, and **Last Known Ledger (`B`, the base "
                "state)**, S3-Hive turns folder synchronization from shaky guesswork "
                "into a predictable state machine that never silently drops data."
            ),
            h2("Inside FolderSyncManager: Persistent Rules and the Three-Way Ledger"),
            p(
                "The entire local sync daemon lives inside one readable, self-contained "
                "module: `crates/s3-fly-swarm/src/folder_sync.rs`. You might expect a "
                "sync engine to rely on OS kernel file-watcher APIs, and many tools "
                "do, right up until macOS sleep/wake cycles, Docker bind mounts, or "
                "giant `git checkout` bursts silently drop kernel events. Instead, "
                "`FolderSyncManager` keeps a durable rule registry and a per-file "
                "cryptographic ledger on disk at `<data_dir>/folder_sync.json`, "
                "guarded in memory by a `parking_lot::RwLock`."
            ),
            p(
                "Each synced folder is defined by a `FolderSyncRule` that binds an "
                "absolute OS directory (`local_path`) to a target S3-Hive `bucket`, "
                "an optional key `prefix` (cleaned up to strip leading and trailing "
                "slashes), and a strict `StorageVisibility` privacy lane (`Common`, "
                "`PrivateVault`, or `LocalOnly`). Right beside the rules map, "
                "`SyncPersistedState` holds the three-way base ledger: a nested "
                "`BTreeMap` keyed by `rule_id` and normalized POSIX relative path "
                "(`rel_path`), pointing to a `SyncedFileRecord`."
            ),
            code(
                "rust",
                "Listing 13-1: Persistent sync rules, three-way ledger record, and atomic state commit (crates/s3-fly-swarm/src/folder_sync.rs)",
                """
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderSyncRule {
    pub id: String,
    pub local_path: PathBuf,
    pub bucket: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub scope: StorageVisibility,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
    pub last_synced_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_uploaded: usize,
    #[serde(default)]
    pub last_downloaded: usize,
    #[serde(default)]
    pub last_deleted: usize,
    #[serde(default)]
    pub last_conflicts: usize,
}

/// Last known synchronized state of one relative file path for 3-way merge.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SyncedFileRecord {
    local_blake3: String,
    remote_blake3_root: String,
    remote_version_id: String,
    size: u64,
    synced_at: DateTime<Utc>,
}

fn persist_locked(&self, st: &SyncPersistedState) -> Result<()> {
    let json = serde_json::to_vec_pretty(st)
        .map_err(|e| S3FlyError::Serialization(e.to_string()))?;
    let tmp = self.root.join(format!("folder_sync.{}.tmp", Uuid::new_v4()));
    {
        let mut f = File::create(&tmp)?;
        f.write_all(&json)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, &self.state_path)?;
    Ok(())
}
                """,
            ),
            clever(
                "Why SyncedFileRecord Tracks Both local_blake3 and remote_blake3_root",
                "Here's a sneaky catch when you sync an encrypted, erasure-coded "
                "object store: the hash of the plain file sitting on your MacBook "
                "(`local_blake3`) will *never* match the encrypted shard Merkle root "
                "stored in the cluster catalog (`remote_blake3_root`). Why? Because "
                "every `PUT` generates a brand-new random 96-bit AES-256-GCM nonce for "
                "each stripe! Upload the exact same `budget.xlsx` twice in a row, and "
                "you get two completely different ciphertexts and Merkle roots.\n\n"
                "By saving `local_blake3` (the plaintext fingerprint), "
                "`remote_blake3_root` (the encrypted shard Merkle root), and "
                "`remote_version_id` together in `SyncedFileRecord`, "
                "`FolderSyncManager` can answer \"did my laptop change?\" purely by "
                "hashing local disk bytes, and \"did the swarm change?\" purely from a "
                "cheap metadata listing (`list_objects_v2`), without downloading a "
                "single remote shard! We only download actual file bytes when the "
                "remote catalog really moved, or when both sides edited offline and "
                "we want to check whether they happened to make the exact same change.",
            ),
            h3("The 5-Second Autonomous Background Loop"),
            p(
                "When `HiveOrganism::spawn_background_loops()` starts up (in "
                "`crates/s3-fly-swarm/src/organism.rs`), loop #7 wakes up every "
                "**5 seconds** on the Tokio runtime and runs "
                "`folder_sync.sync_all_enabled(&org7)`. Every 6th tick (30 seconds), "
                "that same lightweight timer piggybacks `refresh_local_telemetry()` to "
                "update live OS free disk space and uptime stats. You don't have to "
                "wait 5 seconds during testing or manual runs either: calling "
                "`POST /_fly/sync-folders/{id}/run` triggers an immediate pass, and "
                "`POST /_fly/sync-folders/{id}/toggle` pauses a rule cleanly without "
                "wiping its ledger."
            ),
            p(
                "There's an important async-programming detail hidden inside "
                "`sync_rule_once`. Walking a folder tree and computing BLAKE3 hashes "
                "across gigabytes of files is synchronous disk and CPU work. If you "
                "ran `scan_local_dir` directly on a Tokio worker thread, it would clog "
                "the runtime and stall incoming S3 HTTP requests and SWIM gossip "
                "heartbeats. So step 1 pushes the entire recursive scan onto Tokio's "
                "dedicated blocking thread pool with "
                "`tokio::task::spawn_blocking(move || scan_local_dir(&local_root)).await`, "
                "returning a clean, sorted `BTreeMap<String, (String, u64)>` that maps "
                "each relative path to `(blake3_hex, size_bytes)`."
            ),
            p(
                "Step 2 grabs the current remote snapshot from "
                "`hive.list_objects_v2(&rule.bucket, \"\", None, 1000, None)`. It "
                "skips `is_delete_marker` tombstones and `.s3fly_folder` directory "
                "placeholders, filters strictly to `obj.storage_scope == rule.scope` "
                "and `viewer.can_view_object(&obj)`, and strips any configured "
                "`rule.prefix`. Step 3 builds the sorted union of every path known to "
                "any of the three snapshots and runs the reconciliation rules."
            ),
            h2("The Six-Case, Eight-Scenario Reconciliation Algebra"),
            p(
                "Don't let the word \"algebra\" scare you off. For any relative path "
                "`p` (like `budget.xlsx`), the reconciler just asks three plain "
                "questions: Is it on my laptop right now (`L`)? Is it in the hive "
                "right now (`R`)? And was it in our Polaroid ledger last time (`B`)? "
                "Evaluating the triple `(L[p], R[p], B[p])` gives a single exact "
                "answer every time:"
            ),
            eq(
                "P = keys(L) &cup; keys(R) &cup; keys(B) &nbsp;&nbsp;&rArr;&nbsp;&nbsp; "
                "&Delta;(p) = Reconcile( L[p], R[p], B[p] ) &nbsp; &forall; p &isin; P",
                "Where `local_changed` = (`L[p].blake3 != B[p].local_blake3`) and "
                "`remote_changed` = (`R[p].blake3_root != B[p].remote_blake3_root` OR "
                "`R[p].version_id != B[p].remote_version_id`).",
            ),
            fig(
                "../diagrams/08-bidirectional-folder-sync-and-p2p.svg",
                "Figure 13-1: Bidirectional 3-way BLAKE3 local folder sync reconciler, iroh QUIC v2 binary framing, and complete conflict decision matrix.",
                "wide",
            ),
            p(
                "Because each slot in `(local_opt, remote_opt, prev_opt)` is a Rust "
                "`Option`, the compiler's exhaustive `match` check makes it impossible "
                "to forget an edge case. Expanding `Case C`, `Case D`, and `Case E` "
                "with `local_changed` and `remote_changed` gives the complete six-case, "
                "eight-scenario decision matrix shown in Table 13-1."
            ),
            table(
                "Table 13-1: Complete Three-Way Reconciliation Decision Matrix (`FolderSyncManager::sync_rule_once`)",
                [
                    "Case",
                    "Local (`L`)",
                    "Remote (`R`)",
                    "Ledger (`B`)",
                    "Condition & Semantic Meaning",
                    "Action Taken & Ledger Update",
                ],
                [
                    [
                        "**A**",
                        "Present",
                        "Absent",
                        "Absent",
                        "Brand-new local file created since last sync.",
                        "Encrypt & RS-upload via `put_object_scoped`; insert new `SyncedFileRecord` (`uploaded += 1`).",
                    ],
                    [
                        "**B**",
                        "Absent",
                        "Present",
                        "Absent",
                        "Brand-new remote object uploaded from another device.",
                        "Download via `get_object_for_viewer`, swap atomically onto disk; insert ledger record (`downloaded += 1`).",
                    ],
                    [
                        "**C1**",
                        "Absent",
                        "Present",
                        "Present",
                        "**Delete vs. Edit Conflict**: Local deleted, but `remote_changed == true`.",
                        "Safety wins! Pull new remote version atomically to disk instead of deleting remote edits (`downloaded += 1`).",
                    ],
                    [
                        "**C2**",
                        "Absent",
                        "Present",
                        "Present",
                        "**Clean Local Delete**: Local deleted and `remote_changed == false`.",
                        "Propagate deletion to Hive (`delete_object(..., \"folder-sync\")`); remove ledger entry (`deleted_remote += 1`).",
                    ],
                    [
                        "**D1**",
                        "Present",
                        "Absent",
                        "Present",
                        "**Edit vs. Delete Conflict**: Remote deleted, but `local_changed == true`.",
                        "Safety wins! Preserve local edit by re-uploading to Hive; refresh ledger record (`uploaded += 1`).",
                    ],
                    [
                        "**D2**",
                        "Present",
                        "Absent",
                        "Present",
                        "**Clean Remote Delete**: Remote deleted and `local_changed == false`.",
                        "Remove local file (`fs::remove_file`); remove ledger entry (`deleted_local += 1`).",
                    ],
                    [
                        "**E1**",
                        "Present",
                        "Present",
                        "Present",
                        "`(local_changed=false, remote_changed=false)`: steady state.",
                        "Zero I/O, zero network traffic (`unchanged += 1`).",
                    ],
                    [
                        "**E2**",
                        "Present",
                        "Present",
                        "Present",
                        "`(local_changed=true, remote_changed=false)`: unilateral local edit.",
                        "Push updated local bytes to Hive; advance ledger (`uploaded += 1`).",
                    ],
                    [
                        "**E3**",
                        "Present",
                        "Present",
                        "Present",
                        "`(local_changed=false, remote_changed=true)`: unilateral remote edit.",
                        "Pull updated remote bytes atomically to disk; advance ledger (`downloaded += 1`).",
                    ],
                    [
                        "**E4**",
                        "Present",
                        "Present",
                        "Present / Absent",
                        "Both modified (or first-time join), **identical plaintext BLAKE3**.",
                        "Convergent edit! Refresh ledger with remote root/version; no conflict copy created (`unchanged += 1`).",
                    ],
                    [
                        "**E5**",
                        "Present",
                        "Present",
                        "Present / Absent",
                        "**True Offline Conflict**: Both modified (or first-join) with *different* plaintext.",
                        "Copy local edit to `<stem>.sync-conflict-<node>.<ext>`, atomically write remote bytes to canonical path (`conflicts_preserved += 1`).",
                    ],
                    [
                        "**F**",
                        "Absent",
                        "Absent",
                        "Present",
                        "Both sides deleted independently while offline.",
                        "Prune stale ledger entry (`next_ledger.remove(&rel)`).",
                    ],
                ],
            ),
            h3("Why Edit Always Beats Delete (Cases C1 and D1)"),
            p(
                "Take a closer look at the safety bias built into Cases C1 and D1. "
                "Suppose Alice deletes `roadmap.md` on her Studio Mac at 10:00 AM "
                "while Bob is offline on a train revising that same `roadmap.md`. "
                "When Bob's laptop reconnects, his syncer sees `(Some(bob_hash), None, "
                "Some(prev))`. Because `bob_hash != prev.local_blake3`, Case D1 kicks "
                "in: instead of blindly obeying Alice's delete and throwing away two "
                "hours of Bob's writing, S3-Hive re-uploads Bob's updated version to "
                "the hive so Alice gets it back on her next 5-second tick. Flip it "
                "around, and if Bob deleted the file on the train while Alice edited "
                "it at home, Case C1 spots `remote_changed == true` and pulls Alice's "
                "new draft right back onto Bob's laptop. A delete *only* spreads when "
                "the other side hasn't been touched since the last ledger snapshot."
            ),
            h3("Zero-Data-Loss Offline Conflicts and Convergent Short-Circuiting (Case E)"),
            p(
                "Now let's come back to our airplane `budget.xlsx` moment: **Case E5**, "
                "where both people edited the exact same path offline, or where you "
                "link a folder that already has files to a bucket that already has "
                "files (`prev_opt == None`). Before creating a conflict copy, "
                "`FolderSyncManager` runs a smart shortcut: it downloads the remote "
                "plaintext bytes and hashes them with "
                "`let remote_plain_hash = blake3_hex(&remote_bytes)`. If "
                "`&remote_plain_hash == l_hash` (say, both machines ran the exact same "
                "code formatter, or you copied a big photo archive by USB before "
                "turning sync on), Case E4 quietly fast-forwards the ledger without "
                "creating a single duplicate conflict file!"
            ),
            p(
                "Only when the two plaintext hashes genuinely differ does S3-Hive call "
                "`make_conflict_path(&abs_local, &hive.local_node_id)`. Notice a small "
                "thoughtful detail here: it keeps the original file extension at the "
                "end so macOS Quick Look, Excel, and Photoshop still recognize and "
                "open the file right away. It slugifies the local node ID into "
                "`<stem>.sync-conflict-<slugified_node>.<ext>` (for example, "
                "`budget.sync-conflict-macbook-pro.xlsx` or "
                "`notes.sync-conflict-hive-node-1.txt`). First it copies your local "
                "airplane edit safely into that conflict sibling. Next it atomically "
                "swaps the remote version into `abs_local` and updates the ledger to "
                "track the canonical file. Five seconds later on the very next tick, "
                "that new `.sync-conflict-*` file looks like a brand-new local file "
                "(Case A!), so S3-Hive automatically uploads it to the swarm too. That "
                "way both you and your partner can see both versions side by side and "
                "merge them calmly."
            ),
            code(
                "rust",
                "Listing 13-2: True offline conflict preservation and extension-safe conflict naming (crates/s3-fly-swarm/src/folder_sync.rs)",
                """
(true, true) => {
    // TRUE CONFLICT: BOTH sides edited offline!
    // Check if contents actually ended up identical first.
    if let Ok((_, remote_bytes)) = hive
        .get_object_for_viewer(&rule.bucket, r_key, None, &viewer)
        .await
    {
        let remote_plain_hash = blake3_hex(&remote_bytes);
        if &remote_plain_hash == l_hash {
            next_ledger.insert(rel, SyncedFileRecord {
                local_blake3: l_hash.clone(),
                remote_blake3_root: r_root.clone(),
                remote_version_id: r_ver.clone(),
                size: *l_size,
                synced_at: Utc::now(),
            });
            report.unchanged += 1;
        } else {
            // Preserve local edit in `<stem>.sync-conflict-<node>.<ext>`
            // and write remote version cleanly to `abs_local`: ZERO DATA LOSS!
            let conflict_path =
                make_conflict_path(&abs_local, &hive.local_node_id);
            let _ = fs::copy(&abs_local, &conflict_path);
            if write_file_atomic(&abs_local, &remote_bytes).is_ok() {
                next_ledger.insert(rel, SyncedFileRecord {
                    local_blake3: remote_plain_hash,
                    remote_blake3_root: r_root.clone(),
                    remote_version_id: r_ver.clone(),
                    size: remote_bytes.len() as u64,
                    synced_at: Utc::now(),
                });
                report.conflicts_preserved += 1;
            }
        }
    }
}

fn make_conflict_path(orig: &Path, node_id: &str) -> PathBuf {
    let tag = s3_fly_core::slugify_bucket(node_id);
    let stem = orig.file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let name = match orig.extension().map(|e| e.to_string_lossy().to_string()) {
        Some(ext) if !ext.is_empty() => format!("{stem}.sync-conflict-{tag}.{ext}"),
        _ => format!("{stem}.sync-conflict-{tag}"),
    };
    orig.with_file_name(name)
}
                """,
            ),
            h2("Crash-Safe Atomic Swaps & Real-World Filesystem Hazards"),
            p(
                "Writing a sync engine that passes unit tests on tidy in-memory "
                "folders is the easy part. Surviving a real macOS Finder directory or "
                "Linux workstation means guarding against four everyday OS hazards: "
                "half-written files during power loss, desktop clutter files, infinite "
                "symlink loops, and accidental privacy-lane leaks."
            ),
            h3("Atomic Download Swaps (`write_file_atomic`)"),
            p(
                "Here's a rule every serious storage engineer learns the hard way: "
                "never overwrite a user's live document in place. Suppose your laptop "
                "battery dies halfway through writing a 40 MiB Keynote deck, or macOS "
                "Spotlight opens the file while only half its bytes have hit the SSD. "
                "Without protection, you're left with a torn, unreadable file or a "
                "zero-byte husk. S3-Hive prevents torn writes completely by doing an "
                "all-or-nothing POSIX atomic swap in `write_file_atomic`:"
            ),
            code(
                "rust",
                "Listing 13-3: Crash-safe atomic swap and filesystem hazard guards (crates/s3-fly-swarm/src/folder_sync.rs)",
                """
fn write_file_atomic(target: &Path, data: &[u8]) -> Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = target.with_extension(
        format!("s3hive-tmp-{}", &Uuid::new_v4().to_string()[..6])
    );
    {
        let mut f = File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, target)?;
    Ok(())
}

fn should_ignore_rel_path(rel: &str) -> bool {
    for seg in rel.split('/') {
        if seg.is_empty()
            || seg == ".DS_Store"
            || seg == ".git"
            || seg == "Thumbs.db"
            || seg.starts_with("._")
            || seg.ends_with(".tmp")
            || seg.ends_with(".part")
            || seg.ends_with(".s3hive-tmp")
        {
            return true;
        }
    }
    false
}
                """,
            ),
            p(
                "Look at how cleanly this works. Because `tmp` sits inside the exact "
                "same parent folder as `target` (guaranteeing both paths live on the "
                "same filesystem mount), `f.sync_all()` flushes every byte and inode "
                "update down to flash storage before `fs::rename(&tmp, target)` flips "
                "the directory pointer in one atomic step. Any app reading the file at "
                "that instant sees either the complete old file or the complete new "
                "file, never a broken half-written mix. And notice that `persist_locked` "
                "(Listing 13-1) uses the exact same `write -> sync_all -> rename` "
                "pattern to keep `folder_sync.json` safe too."
            ),
            h3("OS Clutter Filters, Symlink Loops & Cross-Platform Paths"),
            p(
                "Desktop operating systems love dropping hidden housekeeping files "
                "into folders the second you open them in Finder or Explorer. Syncing "
                "that noise between machines causes endless ping-pong conflicts and "
                "clutters your buckets. `should_ignore_rel_path` checks every segment "
                "of a path (so nested clutter inside subfolders gets caught too) and "
                "skips:"
            ),
            bullets([
                "**macOS Finder & Resource Forks (`.DS_Store`, `._*`)**: Finder rewrites `.DS_Store` just because you scrolled a folder window, and AppleDouble `._*` sidecar files hold macOS-only metadata that just looks like junk on Linux.",
                "**Windows Explorer Thumbnails (`Thumbs.db`)**: Locked thumbnail caches that trigger constant fake edits.",
                "**Git Metadata Directories (`.git`)**: Syncing `.git/index` and loose packfiles asynchronously across two machines is famous for corrupting repositories when `HEAD` arrives before its pack objects. Skipping `.git` protects your repo history while still syncing all your normal working-tree source files.",
                "**In-Flight Partial Downloads (`*.tmp`, `*.part`, `*.s3hive-tmp`)**: Stops S3-Hive from uploading half-finished Chrome or Safari `.part` downloads or its own temporary staging files.",
            ]),
            warning(
                "Why Symlinks Are Strictly Skipped (ft.is_symlink)",
                "While walking folders in `scan_recursive`, S3-Hive inspects "
                "`entry.file_type()?` (which uses `lstat` instead of following links) "
                "and immediately skips symlinks with `if ft.is_symlink() { continue; }`. "
                "Following symbolic links opens up two nasty traps: (1) an accidental "
                "loop (`ln -s .. loop`) sends the 5-second scanner spinning forever "
                "until it hits `ENAMETOOLONG` or burns through RAM, and (2) unpacking "
                "a shady archive containing a symlink to `~/.ssh/id_ed25519` or "
                "`/etc/passwd` would quietly upload your private host secrets into a "
                "shared family bucket. Ignoring symlinks closes both holes for good.",
            ),
            p(
                "Finally, `scan_recursive` converts Windows backslashes via "
                "`rel_path.to_string_lossy().replace('\\\\', \"/\")` so S3 keys always "
                "use clean POSIX forward slashes no matter which OS uploaded them. "
                "And `guess_content_type` maps common extensions (`.png`, `.jpg`, "
                "`.webp`, `.mp4`, `.mov`, `.pdf`, `.json`, `.md`, `.txt`, `.rs`) to "
                "accurate MIME types so synced files preview cleanly in browsers and "
                "the S3-Hive Web UI."
            ),
            h3("Scope-Aware Zero-Knowledge Syncing (`Common`, `PrivateVault`, `LocalOnly`)"),
            p(
                "Every `FolderSyncRule` carries a `scope: StorageVisibility`. That "
                "means Dropbox-style local folder mirroring fits right into the three "
                "privacy lanes we built in Part II:"
            ),
            bullets([
                "**`Common` Sync Rules**: Mirror a shared folder like `~/FamilyPhotos` into a shared bucket (`family-cloud`). Every device in the Swarm Group gets the files through SWIM catalog gossip and encrypted Reed-Solomon shards.",
                "**`PrivateVault` Sync Rules**: Mirror a sensitive folder like `~/Taxes-2026` with true zero-knowledge privacy. When scanning remote objects, `sync_rule_once` checks `obj.storage_scope == rule.scope && viewer.can_view_object(&obj)` and decrypts each opaque vault object key back to its real path via `hive.resolve_readable_key(&rule.bucket, &obj)`. On your MacBook, you see clean filenames like `w2-2026.pdf`. On your brother's NAS hosting your backup shards, the catalog holds only an encrypted key and unreadable ciphertext!",
                "**`LocalOnly` Sync Rules**: Give you versioned, crash-safe local backup inside your own machine's `DiskShardStore` without shipping a single byte to other peers.",
            ]),
            h2("Worked Trace: Our Airplane Budget Edit & Conflict-Free Recovery"),
            p(
                "Let's replay our Friday airplane story from start to finish and watch "
                "all the pieces click together: the 3-way BLAKE3 ledger, atomic file "
                "swaps, conflict copies, and NAT-punching P2P replication. We'll "
                "follow `budget.xlsx` mirrored between **Laptop A** (`macbook-pro`, "
                "your laptop on the flight) and **iMac B** (`mac-studio`, your "
                "partner's computer at home) inside bucket `family-cloud` (scope "
                "`Common`)."
            ),
            table(
                "Table 13-2: Chronological End-to-End Trace of Concurrent Offline Editing & Zero-Data-Loss Resolution",
                ["Time", "Event", "Laptop A State `(L, R, B)`", "Reconciler Action & Resulting Files"],
                [
                    [
                        "**T0**",
                        "Laptop A creates `budget.xlsx` (`h0`) before leaving for the airport.",
                        "`(Some(h0), None, None)` -> **Case A**",
                        "Laptop A encrypts, RS-encodes, and uploads `v1` (`root1`). Ledger records `(h0, root1, v1)`. iMac B runs **Case B** 5s later and atomically pulls `h0`.",
                    ],
                    [
                        "**T1**",
                        "Laptop A boards the flight (offline) and updates hotel costs -> `hA`. At home, partner adds car rental -> `hB`.",
                        "Laptop A unreachable; iMac B sees `(Some(hB), Some(root1,v1), Some(h0,root1,v1))` -> **Case E2**",
                        "iMac B uploads `v2` (`root2`) across the hive and updates its ledger to `(hB, root2, v2)`.",
                    ],
                    [
                        "**T2**",
                        "Laptop A lands and joins hotel Wi-Fi. `iroh 1.6` QUIC punches through hotel NAT and gossips catalog delta (`v2`, `root2`).",
                        "Laptop A scans disk (`hA`) and catalog (`root2, v2`) vs ledger (`h0, root1, v1`). Both `local_changed` and `remote_changed` are `true` -> **Case E5**.",
                        "Laptop A downloads `v2` plaintext (`hB`), confirms `hB != hA`, copies `hA` to `budget.sync-conflict-macbook-pro.xlsx`, and atomically swaps `hB` into `budget.xlsx`.",
                    ],
                    [
                        "**T3**",
                        "5 seconds later (next sync tick on Laptop A).",
                        "`budget.sync-conflict-macbook-pro.xlsx` has `(Some(hA), None, None)` -> **Case A**.",
                        "Conflict sibling automatically uploads to Hive; iMac B downloads it via **Case B** so both partners see both versions!",
                    ],
                    [
                        "**T4**",
                        "You merge both sets of numbers into `budget.xlsx` (`hM`) and delete the `.sync-conflict` file.",
                        "`budget.xlsx`: **Case E2** (upload `hM`). Conflict sibling: `(None, Some(unchanged), Some(prev))` -> **Case C2**.",
                        "Merged `hM` replicates cleanly to iMac B (**Case E3**); clean deletion of the conflict sibling propagates (**Case D2**), leaving both folders spotless.",
                    ],
                ],
            ),
            note(
                "How Sync Traffic Crosses Hotel Firewalls Without Port Forwarding",
                "Look closely at step **T2** in Table 13-2 and the lower half of "
                "Figure 13-1. When Laptop A wakes up behind restrictive hotel Wi-Fi "
                "NAT, `FolderSyncManager` never opens a custom socket of its own: it "
                "just calls `hive.put_object_scoped` and `hive.get_object_for_viewer`. "
                "Underneath `HiveOrganism`, S3-Hive's `iroh 1.6` QUIC v2 transport "
                "(`ALPN = b\"s3-hive/p2p/2\"`) wraps binary `postcard`-encoded "
                "`P2pRequest` frames prefixed with the 4-byte magic header "
                "`SH\\x02\\x00` (up to `MAX_FRAME_BYTES = 64 MiB`). It punches UDP "
                "holes straight to your home machines, or falls back transparently "
                "to encrypted N0 DERP relays whenever symmetric NAT blocks direct "
                "UDP. Folder sync gets zero-config global NAT traversal for free.",
            ),
        ],
    }


def chapter_14() -> dict:
    return {
        "part": 4,
        "part_title": "Ecosystem Compatibility, Folder Sync & Native GPU Craft",
        "part_subtitle": (
            "Dropbox-style conflict-free folder mirroring, authentic AWS S3 XML "
            "compatibility, and 60fps Apple Metal interfaces in pure Rust."
        ),
        "number": 14,
        "title": "Speaking Native S3 & Painting 60 FPS Honeycombs on Apple Metal",
        "epigraph": (
            "A storage engine nobody's tools can talk to is a science project; "
            "a storage engine nobody's family wants to open is an abandoned science project.",
            "S3-Hive Design Manifesto",
        ),
        "summary": (
            "This chapter looks at the two outward faces of S3-Hive: how it talks "
            "to existing backup tools, and how it feels in a human's hands. Part A "
            "walks through `s3-fly-server` on `axum 0.8`, explaining why speaking "
            "authentic AWS S3 XML, SigV4 authentication, streaming multipart "
            "uploads, and O(1) HTTP 206 range seeks makes `aws s3`, `restic`, and "
            "`rclone` work out of the box. Part B steps inside `s3-fly-desktop` to "
            "show why pure Rust + GPUI on Apple Metal beats heavy Electron apps, "
            "how a restaurant-kitchen async bridge keeps the UI at a silky 60 FPS, "
            "how the 3D isometric honeycomb is painted on Metal, and why everyday "
            "people deserve calm, jargon-free design across desktop and mobile."
        ),
        "blocks": [
            h2("Part A: Speaking Authentic AWS S3 REST XML (s3-fly-server)"),
            p(
                "One of the easiest traps in storage software is inventing your own "
                "custom JSON API and promising to write CLI tools, backup plugins, "
                "and mobile SDKs \"later.\" The software world already agreed on a "
                "universal wall outlet for object storage twenty years ago: the "
                "**Amazon S3 REST XML protocol**."
            ),
            p(
                "Think about what happens when your storage engine plugs straight into "
                "that standard outlet. Every backup app, command-line tool, photo "
                "syncer, and media server built over the past two decades already "
                "knows how to talk S3. By speaking S3 faithfully down to its XML "
                "namespace (`http://s3.amazonaws.com/doc/2006-03-01/`), quoted ETags, "
                "query-string subresources, and AWS Signature Version 4 "
                "(`AWS4-HMAC-SHA256`) signing math, S3-Hive works right out of the "
                "box with `aws s3`, `restic`, `rclone`, `boto3`, `s5cmd`, Cyberduck, "
                "and modern video players. You don't have to install custom browser "
                "extensions, third-party sync plugins, or brittle kernel FUSE drivers."
            ),
            h3("Unified Router Architecture on `axum 0.8`"),
            p(
                "Inside `crates/s3-fly-server/src/router.rs`, "
                "`build_router_with_options` mounts four separate protocol planes onto "
                "a single `axum 0.8` HTTP router wrapped in "
                "`tower_http::cors::CorsLayer` and a generous "
                "`DefaultBodyLimit::max(2 * 1024 * 1024 * 1024)` (2 GiB per request, "
                "replacing axum's tiny default 2 MiB ceiling so large single-shot "
                "uploads and huge multipart chunks flow right through):"
            ),
            bullets([
                "**Human Web UI & Mobile PWA (`/ui`, `/ui/manifest.json`)**: Includes friendly content negotiation on `GET /`. When a web browser visits `/` with `Accept: text/html` and no S3 query parameters, `s3_list_buckets` sends an HTTP `307 Temporary Redirect` straight to `/ui`. Meanwhile, `aws s3 ls` and `curl` get pure `ListAllMyBucketsResult` XML.",
                "**Organism Control & Telemetry Plane (`/_fly/*`)**: JSON endpoints powering the Web UI, CLI operators, Pollinator guest passes, encrypted S3 Cloud Witnesses, local folder sync rules, AI Cortex evolution, and chaos-testing triggers.",
                "**Mutually Authenticated Mesh RPC Plane (`/_peer/*`)**: Peer-to-peer shard replication, SWIM gossip deltas, and BitTorrent Swarm Group piece exchange locked down by `X-Hive-Auth` BLAKE3 MACs.",
                "**Standard AWS S3 Path-Style REST Plane (`/`, `/{bucket}`, `/{bucket}/{*key}`)**: Routed dynamically by HTTP verb and query-string subresource (`?versioning`, `?encryption`, `?lifecycle`, `?tagging`, `?policy`, `?cors`, `?versions`, `?uploads`, `?delete`, `?uploadId=...&partNumber=...`).",
            ]),
            p(
                "XML responses are built in `crates/s3-fly-server/src/xml.rs` "
                "(alongside `quick-xml 0.37` in the workspace dependencies), with "
                "strict RFC entity escaping (`xml_escape` converting `&`, `<`, `>`, "
                "`\"`, `'`) so a filename like `Mom & Dad's Trip.jpg` never creates "
                "broken XML that crashes `aws-sdk` or `restic`. Every "
                "`s3_err_response` also returns a genuine "
                "`<Error><Code>...</Code><Message>...</Message><Resource>...</Resource>"
                "<RequestId>...</RequestId></Error>` body with an `x-amz-request-id` "
                "UUID header and the exact HTTP status codes clients expect (`404 "
                "NoSuchKey`, `403 AccessDenied`, `403 SignatureDoesNotMatch`, `412 "
                "PreconditionFailed`, `416 InvalidRange`, `503 SlowDown`)."
            ),
            h3("The Unified Security & SigV4 Admission Gate"),
            p(
                "Before any S3 bucket or object handler touches your files, the "
                "request has to get past `check_immune_and_presign` (Listing 14-1). "
                "Think of it as a single sharp bouncer standing at the front door in "
                "under 90 lines of Rust. It runs three checks in order: per-client "
                "adaptive rate limiting through `ImmuneSystem::check_rate_limit`, "
                "query-string presigned share-link verification "
                "(`X-Amz-Algorithm=AWS4-HMAC-SHA256`), and full "
                "`Authorization: AWS4-HMAC-SHA256` header verification. That header "
                "check even validates `x-amz-content-sha256` against the actual "
                "request body bytes while respecting the `UNSIGNED-PAYLOAD` and "
                "`STREAMING-*` markers that official AWS SDKs send."
            ),
            code(
                "rust",
                "Listing 14-1: Unified Immune rate-limiter and AWS SigV4 verification gate (crates/s3-fly-server/src/router.rs)",
                """
fn check_immune_and_presign(
    state: &AppState,
    method: &Method,
    uri: &Uri,
    headers: &HeaderMap,
    query: &BTreeMap<String, String>,
    body: &[u8],
) -> std::result::Result<(), Response> {
    let client = client_key_from_headers(headers);
    if let Err(wait_ms) = state.hive.immune.check_rate_limit(&client) {
        return Err(s3_err_response(
            S3FlyError::SlowDown(format!("retry after {wait_ms}ms")),
            uri.path(),
        ));
    }

    let mut authenticated = false;

    if query.contains_key("X-Amz-Algorithm") {
        let host = headers.get("host").and_then(|v| v.to_str().ok())
            .unwrap_or(&state.hive.bind_addr);
        verify_presigned_query(
            method.as_str(), uri.path(), host, query, &state.hive.creds, Utc::now(),
        ).map_err(|e| s3_err_response(e, uri.path()))?;
        authenticated = true;
    } else if let Some(auth_hdr) = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
    {
        if auth_hdr.starts_with("AWS4-HMAC-SHA256 ") {
            let mut hdr_map = BTreeMap::new();
            for (k, v) in headers.iter() {
                if let Ok(s) = v.to_str() {
                    hdr_map.insert(k.as_str().to_ascii_lowercase(), s.to_string());
                }
            }
            let declared_sha = hdr_map.get("x-amz-content-sha256")
                .map(String::as_str).unwrap_or("");
            let actual_sha = sha256_hex(body);
            let payload_hash = if declared_sha == "UNSIGNED-PAYLOAD"
                || declared_sha.starts_with("STREAMING-")
            {
                declared_sha
            } else {
                if !declared_sha.is_empty() && declared_sha != actual_sha {
                    return Err(s3_err_response(
                        S3FlyError::SignatureDoesNotMatch(
                            "x-amz-content-sha256 mismatch with request body".into()
                        ),
                        uri.path(),
                    ));
                }
                actual_sha.as_str()
            };
            verify_sigv4_header(
                method.as_str(), uri.path(), uri.query().unwrap_or(""),
                &hdr_map, payload_hash, auth_hdr, &state.hive.creds,
            ).map_err(|e| s3_err_response(e, uri.path()))?;
            authenticated = true;
        }
    }

    if state.require_s3_auth && !authenticated {
        let is_ui_session =
            state.web_auth.is_enabled() && state.web_auth.is_authorized(headers);
        let has_pass =
            headers.get("x-s3fly-pass").is_some() || query.contains_key("pass");
        if !is_ui_session && !has_pass {
            return Err(s3_err_response(
                S3FlyError::AccessDenied(
                    "S3 request requires AWS SigV4 header or presigned URL".into(),
                ),
                uri.path(),
            ));
        }
    }
    Ok(())
}
                """,
            ),
            h3("O(1) Stripe-Selective Range Reads & Ecosystem Feature Matrix"),
            p(
                "One feature really shines the first time you scrub through a 4K "
                "family video or restore one small file out of a huge `restic` backup "
                "pack: **HTTP 206 Byte-Range reads** (`Range: bytes=start-end` or "
                "suffix `bytes=-N`). In a naive erasure-coded store, answering a "
                "64 KiB read from the middle of a 2 GiB movie forces the server to "
                "download and Reed-Solomon decode all 2 GiB just to cut out 64 KiB! "
                "Inside `s3_object_dispatch`, S3-Hive parses the `Range` header with "
                "`parse_byte_range`, calls `hive.get_object_range_for_viewer`, and "
                "decodes **only the stripes touching `[start, end]`**. It answers "
                "with `206 Partial Content`, `Content-Range: bytes start-end/total`, "
                "and a handy diagnostic header `x-hive-stripes-decoded: 1`. Jumping "
                "straight to minute 42 of a 4 GiB movie decodes just one 4 MiB stripe "
                "in O(1) time and O(1) RAM!"
            ),
            table(
                "Table 14-1: S3 Wire-Compatibility Matrix Across Production Ecosystem Clients",
                ["S3 Feature", "Wire Contract (`s3-fly-server`)", "Real-World Ecosystem Consumer"],
                [
                    [
                        "**Hierarchical Listing**",
                        "`GET /{b}?list-type=2&prefix=&delimiter=/&continuation-token=` -> `<ListBucketResult>` with `<Contents>` & `<CommonPrefixes>`",
                        "`aws s3 ls`, `rclone lsd/lsf`, Cyberduck folder tree browsing",
                    ],
                    [
                        "**Versioning & Time Travel**",
                        "`PUT/GET /{b}?versioning`, `GET /{b}?versions`, `GET /{b}/{k}?versionId=`, `x-amz-delete-marker: true`",
                        "Ransomware rollback, accidental overwrite recovery, S3 versioned backups",
                    ],
                    [
                        "**Lifecycle, CORS, Tags & Policy**",
                        "`?lifecycle`, `?cors`, `?tagging` (bucket & object), `?policy` (JSON), `?encryption` (`SSEAlgorithm=AES256`)",
                        "Automated 30-day retention reaping (background loop #4), web browser media playback",
                    ],
                    [
                        "**Server-Side Copy**",
                        "`PUT /{dst_b}/{dst_k}` with percent-encoded `x-amz-copy-source: /{src_b}/{src_k}` -> `<CopyObjectResult>`",
                        "`aws s3 mv`, `aws s3 cp`, `rclone moveto` without client round-trip",
                    ],
                    [
                        "**Conditional Caching**",
                        "`If-None-Match` -> `304 Not Modified`; `If-Match` mismatch -> `412 Precondition Failed`",
                        "Browsers, CDNs, optimistic-concurrency `rclone` / `restic` lock updates",
                    ],
                    [
                        "**Streaming Multipart**",
                        "`POST ?uploads` -> `PUT ?partNumber=N&uploadId=U` (returns `ETag`) -> `POST ?uploadId=U` / `DELETE ?uploadId=U`",
                        "`aws s3 cp` (>8 MiB auto-multipart), `rclone` parallel chunked uploads",
                    ],
                    [
                        "**O(1) Byte-Range Seek**",
                        "`Range: bytes=start-end` -> `206 Partial Content`, `Accept-Ranges: bytes`, `x-hive-stripes-decoded`",
                        "HTML5 `<video>` scrubbing, `restic` packfile index reads, resumable `curl -C -`",
                    ],
                    [
                        "**SigV4 Header & Presign**",
                        "`AWS4-HMAC-SHA256` header + `x-amz-content-sha256` body hash, or `?X-Amz-Algorithm=...` presigned URLs",
                        "`aws` CLI v2, `restic`, `rclone`, time-limited 5-minute share/download links",
                    ],
                ],
            ),
            h2("Part B: Why Pure Rust + GPUI Beats Electron (The Project Phoenix Pattern)"),
            p(
                "Writing a fast, encrypted storage engine in Rust is only half the "
                "job. Most desktop apps today take their native background daemon and "
                "bolt an **Electron** window on top of it. If you've ever wondered "
                "why a simple chat app or file-sync utility eats half your MacBook's "
                "memory and drains your battery on a flight, Electron is usually the "
                "culprit."
            ),
            p(
                "What does Electron actually ship? Every Electron app bundles its own "
                "private 300 MB copy of the Google Chrome browser (Chromium, the V8 "
                "JavaScript engine, and Node.js) just to draw a sidebar and a list of "
                "files. For a quiet storage app meant to stay open in your macOS Dock "
                "or menu bar all day, that tax hurts: 400 to 800 MB of RAM eaten while "
                "sitting completely idle, noticeable startup lag, periodic JavaScript "
                "garbage-collection pauses that wake up CPU cores and burn battery, "
                "and a clunky JSON-over-HTTP or IPC wall sitting between the UI and "
                "the actual Rust storage state."
            ),
            p(
                "S3-Hive skips that whole split by following the pattern made famous "
                "by Discord's *Project Phoenix* rewrite and Zed Industries' "
                "GPU-accelerated editor: **one unified Rust core driving a native "
                "Apple Metal GPU interface in the very same process**. "
                "`crates/s3-fly-desktop` pulls in "
                "`gpui = { version = \"0.2.2\", features = [\"runtime_shaders\"] }` "
                "right next to the exact same workspace crates (`s3-fly-swarm`, "
                "`s3-fly-server`, `s3-fly-core`) that run inside headless Linux "
                "containers. There's no JavaScript runtime, no hidden Chromium "
                "process tree, and no JSON shuttle between UI and storage: reading a "
                "live cluster snapshot from `HiveOrganism` is an in-memory `Arc` call "
                "measured in microseconds."
            ),
            p(
                "On macOS, `main()` in `crates/s3-fly-desktop/src/main.rs` opens a "
                "native `1280 x 820` Cocoa window backed directly by Apple Metal, "
                "configured with `appears_transparent: true` and custom "
                "`traffic_light_position: Some(point(px(16.0), px(22.0)))`. That gives "
                "us a full-bleed Apple HIG titlebar, native Finder drag-and-drop "
                "through GPUI's `.on_drop(|this, paths: &ExternalPaths, ...|)` "
                "handler, and global `Cmd+K` instant search across every bucket and "
                "unlocked privacy lane."
            ),
            h2("The Non-Blocking Tokio <-> GPUI Async Bridge (state.rs)"),
            p(
                "Putting a multi-threaded Tokio storage engine and a 60 FPS GPU app "
                "inside the same binary brings one classic systems challenge: their "
                "threads run on two different worlds. GPUI handles clicks, layouts, "
                "and Apple Metal draw commands on macOS's single main UI thread "
                "(driven by Grand Central Dispatch and `AppKit`). Meanwhile, "
                "`HiveOrganism`, `axum 0.8`, `iroh 1.6`, and `reqwest` live inside a "
                "multi-threaded Tokio async runtime."
            ),
            analogy(
                "The Restaurant Dining Room and the Kitchen",
                "Picture a well-run neighborhood bistro. The **GPUI main thread** is "
                "the friendly waiter gliding through the dining room: greeting guests, "
                "taking orders, and keeping the room moving smoothly at 60 frames per "
                "second. The **Tokio worker pool** is the hot kitchen behind the "
                "swinging doors, where heavy cooking happens: encrypting a 500 MiB "
                "video, splitting Reed-Solomon shards, and shipping pieces across the "
                "network.\n\n"
                "Now imagine what happens if the waiter walks into the kitchen and "
                "stands frozen in front of the oven for ten minutes waiting for a "
                "roast to finish. Nobody gets menus, nobody gets water, and the whole "
                "dining room locks up! Instead, the waiter writes your order on a "
                "ticket (`tokio::sync::oneshot::channel()`), clips it onto the "
                "kitchen rail (`self.rt.spawn(...)`), and walks right back out to "
                "serve the room. While the chefs cook, they update a little status "
                "board (`Arc<RwLock<Option<TransferProgress>>>`) so the UI can show a "
                "live progress bar. When the dish is ready, the kitchen rings the "
                "service bell (`tx.send(res)`). The waiter picks it up using a weak "
                "table ticket (`cx.entity().downgrade()`) and updates the screen. And "
                "if the guest already left the restaurant (closed the window), the "
                "weak ticket sees an empty chair and cleans up without crashing.",
            ),
            warning(
                "Never Call rt.block_on() Inside a GPUI Click Handler",
                "If a button handler calls `self.core.rt.block_on(hive.put_object(...))` "
                "directly while encrypting and Reed-Solomon encoding a 500 MiB video, "
                "the macOS main thread stalls for seconds. The Metal honeycomb stops "
                "spinning, window resizes pile up, macOS pops up the spinning "
                "beachball cursor, and the user thinks the app just crashed.",
            ),
            clever(
                "The Zero-Freeze Async Bridge: rt.spawn, oneshot, and Weak Entities",
                "`DesktopCore` (`crates/s3-fly-desktop/src/state.rs`) wires up that "
                "kitchen-and-waiter split in three clean pieces so the Metal render "
                "thread never blocks for even a single millisecond:\n\n"
                "1. **Dedicated Embedded Tokio Runtime**: `DesktopCore::boot()` starts "
                "a 4-worker Tokio runtime (`worker_threads(4)`), binds the live S3 "
                "REST + Web UI server on `0.0.0.0:9000` (falling back to ephemeral "
                "port `0.0.0.0:0` if port 9000 is already taken), and spawns "
                "`axum::serve`, all 7 biological background loops, and `iroh 1.6` P2P "
                "on Tokio.\n\n"
                "2. **Fire-and-Observe Transfer Channel**: Every heavy action "
                "(`spawn_upload_local_paths`, `spawn_download_object`, "
                "`spawn_heal_swarm`, `spawn_youth_migration`, `spawn_preview_object`, "
                "`spawn_join_group_passphrase`) makes a "
                "`tokio::sync::oneshot::channel()`, spawns the work onto `self.rt`, "
                "and publishes live progress updates (`title`, `detail`, `fraction`) "
                "into a shared `Arc<RwLock<Option<TransferProgress>>>` using "
                "`parking_lot::RwLock`. Disk reads and writes inside those tasks are "
                "also offloaded via `tokio::task::spawn_blocking`.\n\n"
                "3. **Weak Entity Re-Entry**: Back on GPUI, the UI listener awaits "
                "the `oneshot::Receiver` inside `cx.spawn(...)` holding only a **weak "
                "handle** (`let entity = cx.entity().downgrade()`). When Tokio "
                "finishes, `entity.update(cx, |this, cx| { ... this.refresh(); "
                "cx.notify(); })` safely updates the view on the UI thread, and "
                "cleanly does nothing if the user already closed the window!",
            ),
            code(
                "rust",
                "Listing 14-2: The Tokio <-> GPUI async bridge and 60 FPS Metal frame driver (state.rs & main.rs)",
                """
// crates/s3-fly-desktop/src/state.rs
pub struct DesktopCore {
    pub rt: Arc<Runtime>,
    pub hive: Arc<HiveOrganism>,
    pub web_auth: Arc<WebUiAuth>,
    pub endpoint_url: String,
    pub transfer: Arc<RwLock<Option<TransferProgress>>>,
    // ... sequence counters
}

pub fn spawn_youth_migration(&self) -> oneshot::Receiver<Result<String, String>> {
    let (tx, rx) = oneshot::channel();
    let hive = Arc::clone(&self.hive);
    let transfer = Arc::clone(&self.transfer);
    self.rt.spawn(async move {
        *transfer.write() = Some(TransferProgress {
            title: "Autonomous Youth Migration...".into(),
            detail: "Moving RS shards off aging hosts (>=4yr)...".into(),
            fraction: 0.5,
        });
        let res = hive.migrate_from_aging_devices().await
            .map(|rep| format!("Migrated {} shard(s)", rep.shards_migrated))
            .map_err(|e| e.to_string());
        *transfer.write() = None;
        let _ = tx.send(res);
    });
    rx
}

// crates/s3-fly-desktop/src/main.rs
pub fn action_youth_migration(&mut self, cx: &mut Context<Self>) {
    let rx = self.core.spawn_youth_migration();
    self.set_toast("Migrating shards off aging hardware...", false);
    cx.notify();
    let entity = cx.entity().downgrade();
    cx.spawn(async move |_, cx| {
        if let Ok(res) = rx.await {
            let _ = entity.update(cx, |this, cx| {
                match res {
                    Ok(msg) => this.set_toast(msg, false),
                    Err(e) => this.set_toast(e, true),
                }
                this.refresh();
                cx.notify();
            });
        }
    }).detach();
}

// Continuous 60 FPS vsync animation loop inside `impl Render for S3FlyDesktopApp`
fn render(
    &mut self,
    window: &mut Window,
    cx: &mut Context<Self>,
) -> impl IntoElement {
    window.request_animation_frame();
    cx.on_next_frame(window, |_, _, cx| {
        cx.notify();
    });
    // ... build Apple HIG layout + 3D Metal Hive canvas
}
                """,
            ),
            p(
                "Notice a second quiet timer inside `S3FlyDesktopApp::new`: a "
                "lightweight GPUI timer wakes up every **2 seconds** "
                "(`cx.background_executor().timer(Duration::from_secs(2)).await`) "
                "through a downgraded weak handle to fetch fresh cluster telemetry, "
                "SWIM node states, and recent events with `this.refresh()`. Meanwhile, "
                "`window.request_animation_frame()` plus `cx.on_next_frame` drives the "
                "isometric Metal honeycomb and flying bees smoothly at display refresh "
                "rate without hammering `redb` catalog queries every 16.6 ms."
            ),
            h2("Painting 60 FPS Isometric 3D Honeycombs & Bees on Apple Metal (hive_canvas.rs)"),
            p(
                "Cluster health stats are painfully dry when buried in scrolling JSON "
                "logs. Still, pulling a full 3D game engine like Bevy or a WebGL "
                "runtime into a storage app just to draw ten storage nodes would bloat "
                "compile times and binary size. Instead, "
                "`crates/s3-fly-desktop/src/hive_canvas.rs` paints a lively, "
                "Apple-Arcade-inspired **3D Isometric Aurora Stage** straight through "
                "GPUI's GPU-tessellated `canvas(...)` element and `PathBuilder` vector "
                "primitives. The entire stage compiles into pure Apple Metal draw "
                "calls in 859 lines of dependency-free Rust."
            ),
            h3("1. Axial Isometric Projection & The 37-Slot Honeycomb Spiral"),
            p(
                "Each node in the swarm becomes a lightweight `HiveCellSnapshot`. We "
                "put the local Queen node dead-center at axial coordinate `(0, 0)` and "
                "spiral peers outward through `HEX_SPIRAL: [(i32, i32); 37]` (three "
                "concentric hexagonal rings holding up to 37 visible cells, or a "
                "15-slot horizontal `WIDE` ribbon in `compact` header mode). Each "
                "axial hex coordinate `(q, r)` projects onto the angled tabletop plane "
                "using the vertical foreshortening constant `ISO_Y = 0.56`:"
            ),
            eq(
                "x = c<sub>x</sub> + s &middot; (&radic;3 &middot; q + (&radic;3 / 2) &middot; r)"
                "&nbsp;&nbsp;&nbsp;&nbsp;"
                "y<sub>floor</sub> = c<sub>y</sub> + s &middot; (1.5 &middot; r) &middot; 0.56",
                "Axial-to-isometric projection (`axial_iso_to_pixel`), where `s = hex_r * 1.18` "
                "is cell spacing and `ISO_Y = 0.56` creates a ~34-degree tabletop viewing angle.",
            ),
            h3("2. Feathered Aurora Sky & Vanishing-Point Floor Grid"),
            p(
                "Before drawing a single honeycomb column, `paint_3d_hive_stage` sets "
                "the mood in two passes. First, four gently drifting 5-layer feathered "
                "`paint_soft_bloom` ellipses glow across the sky above `horizon_y` "
                "(`0.34*h`): deep violet (`0x6d28d9`), magenta (`0xc026d3`), "
                "honey-amber (`0xf59e0b`), and a warm golden floor pool (`0xfbbf24`) "
                "underneath the hive whose brightness swells with `burst_intensity` "
                "whenever an upload or Macrophage heal runs. Second, 18 perspective "
                "rays fan out from the horizon down across the floor, crossed by 8 "
                "horizontal depth lines spaced by a power-law perspective curve:"
            ),
            eq(
                "y<sub>grid</sub>(j) = y<sub>horizon</sub> + H<sub>floor</sub> &middot; "
                "( j / N<sub>h</sub> )<sup>2.05</sup> &nbsp;&nbsp;&nbsp; for j = 1 &hellip; 8",
                "Non-linear perspective spacing (`p.powf(2.05)`) packs distant grid lines "
                "tightly near the horizon while expanding foreground tiles naturally toward the viewer.",
            ),
            h3("3. Painter's Algorithm Depth-Sorted 3D Hexagonal Prisms"),
            p(
                "GPUI's `PathBuilder` draws crisp 2D GPU-antialiased vector shapes "
                "without a hardware 3D Z-buffer, so how do closer columns cleanly hide "
                "farther ones? With the classic **Painter's Algorithm**, just like an "
                "oil painter painting the distant sky first, far mountains second, and "
                "foreground trees last. We sort every hex column back-to-front by its "
                "floor coordinate `y_floor` "
                "(`draw_order.sort_by(|&a, &b| placed[a].y_floor.total_cmp(&placed[b].y_floor))`). "
                "Each column's height `extrude_h` tells you its live health at a "
                "glance: Queen columns stand tallest (`26 px` base), `Alive` peers "
                "grow taller as they hold more `shard_count` while breathing gently "
                "with `(t * 2.2 + phase).sin()`, `Suspect` cells crouch low (`10 px`), "
                "`Dead` cells flatten (`5 px`) with a rose fracture X, and "
                "`Quarantined` Byzantine peers sit beneath a glowing violet "
                "containment ring."
            ),
            p(
                "For a flat-front hexagon with corners at `0°, 60°, 120°, 180°, 240°, "
                "300°`, exactly three vertical side walls face the camera: left "
                "(`3->2`), front-center (`2->1`), and right (`1->0`). By shading those "
                "three sides from bright to dark (for the Queen: bright honey-gold "
                "`0xd97706dd` on the left, warm amber `0x92400eee` in front, and deep "
                "espresso `0x451a03ff` on the right), adding 1 px specular vertical "
                "highlights, topping each prism with an inner glowing honey pool sized "
                "to `shard_count`, and dropping a soft black floor shadow underneath, "
                "you get unmistakable 3D depth for almost zero GPU vertex cost."
            ),
            code(
                "rust",
                "Listing 14-3: Painter's Algorithm depth sorting and 3D extruded prism geometry (crates/s3-fly-desktop/src/hive_canvas.rs)",
                """
// Painter's algorithm: sort cells back-to-front by `y_floor` so closer
// 3D prisms cleanly overlap farther ones!
let mut draw_order: Vec<usize> = (0..placed.len()).collect();
draw_order.sort_by(|&a, &b| placed[a].y_floor.total_cmp(&placed[b].y_floor));

for idx in draw_order {
    let p = &placed[idx];
    let r_cell = if p.cell.is_queen { hex_r * 1.06 } else { hex_r * 0.90 };
    paint_3d_hex_prism(
        window, p.x, p.y_floor, r_cell, p.extrude_h,
        p.cell.state, p.cell.is_queen, p.breath, burst, p.cell.shard_count,
    );
}

// Inside paint_3d_hex_prism:
// 1. Cast shadow on 3D floor grid
paint_poly(window, &hex_pts(y_floor + 3.0, radius * 1.08), 0x00000066);

let bot = hex_pts(y_floor, radius);
let top = hex_pts(y_top, radius);

// 2. Paint 3 visible 3D front vertical prism side facets
paint_poly(window, &[top[3], top[2], bot[2], bot[3]], left_col);
paint_poly(window, &[top[2], top[1], bot[1], bot[2]], mid_col);
paint_poly(window, &[top[1], top[0], bot[0], bot[1]], right_col);

// Subtle vertical specular bevel highlights on front prism edges
paint_line(window, f32::from(top[2].x), f32::from(top[2].y),
           f32::from(bot[2].x), f32::from(bot[2].y), 1.0, 0xffffff28);
paint_line(window, f32::from(top[1].x), f32::from(top[1].y),
           f32::from(bot[1].x), f32::from(bot[1].y), 1.0, 0xffffff18);

// 3. Lit Top Hexagonal Cap + inner glowing honey pool + luminous rim
paint_poly(window, &top, top_base);
                """,
            ),
            h3("4. Volumetric 3D Orbiting Bees with Floor Shadows"),
            p(
                "To bring the stage to life, `paint_3d_hive_stage` fills the air above "
                "the honeycomb with three biological bee species tied directly to live "
                "cluster state: **Golden Forager Bees** (11 in full mode, 6 in compact "
                "mode) arcing along curved quadratic Bezier paths (`eval_quad_bezier`) "
                "between `Alive` hosts with parabolic altitude lift `sin(u*pi)*32` and "
                "glowing pollen trails; **Cyan Macrophage Healer Bees** swooping into "
                "tight elliptical orbits around `Dead` or `Suspect` columns; and "
                "**Violet Immune Guard Bees** patrolling `Quarantined` Byzantine "
                "nodes. Each bee rotates into turns using the finite-difference "
                "tangent of its projected velocity (`atan2`), scales larger as it "
                "flies closer (`0.78 + depth_factor * 0.42`), and flaps double wings "
                "at `(t * 28.0 + phase).sin()`. Just as important for depth cues, all "
                "bees are Painter-sorted by `y_floor` and cast altitude-faded dark "
                "ovals onto the floor grid right beneath them so your eye instantly "
                "reads how high each bee is flying."
            ),
            h2("Human-Centered Design: Everyday, Standard & Pro in Apple HIG Daylight"),
            p(
                "Distributed-systems engineers love screens packed with Reed-Solomon "
                "parameters, BLAKE3 Merkle roots, SWIM incarnation counters, and UCB1 "
                "bandit scores. Parents backing up baby photos and designers sharing "
                "client drafts don't! Everyday users deserve calm, jargon-free design "
                "that respects their attention. One of the biggest lessons behind "
                "S3-Hive is simple: **bulletproof encryption doesn't protect anyone "
                "if the app feels intimidating**, because people will quietly drift "
                "right back to unencrypted consumer clouds."
            ),
            analogy(
                "The Cockpit vs. the Dashboard",
                "A commercial airliner tracks thousands of hydraulic pressures, "
                "bleed-air temperatures, and navigation registers, and an engineer "
                "needs every one of them when troubleshooting a fault. Still, when "
                "you rent a family SUV, nobody bolts an Airbus overhead panel above "
                "your windshield. You get a calm speedometer, a fuel gauge, and a "
                "warning light only when something actually needs your attention.\n\n"
                "S3-Hive brings that exact **progressive disclosure** idea to storage "
                "with a single three-way pill (`Everyday | Standard | Pro`) sitting "
                "in the top bar of both the native Metal desktop app (`UserMode` in "
                "`main.rs`) and the Web UI. All three modes run on the exact same "
                "live encrypted `HiveOrganism`. Only the amount of technical cockpit "
                "detail changes.",
            ),
            p(
                "Both interfaces share the same **Apple HIG Daylight** look defined in "
                "`crates/s3-fly-desktop/src/theme.rs` and mirrored as CSS custom "
                "properties in `crates/s3-fly-server/src/web_ui.html`: soft alabaster "
                "canvas (`#f5f5f7`), translucent off-white sidebar rail (`#fbfbfd`), "
                "pure white `16px`-rounded cards (`#ffffff`) lifted by gentle "
                "dual-layer shadows (`light_card_shadows()`), crisp graphite text "
                "(`#1d1d1f`), and Apple System Blue (`#0071e3`) accents. Raw S3 bucket "
                "slugs like `family-cloud` or `dna-backups` turn automatically into "
                "friendly Title Case (`Family Cloud`, `Dna Backups`) via "
                "`humanize_space_name`, and technical storage scopes become plain "
                "human phrases in Everyday mode."
            ),
            table(
                "Table 14-2: Progressive Disclosure Across S3-Hive's Three Operating Modes",
                ["Dimension", "Everyday Mode (Default)", "Standard (`Simple`) Mode", "Pro Workbench (`Tech`) Mode"],
                [
                    [
                        "**Target Persona**",
                        "Family members, non-technical teammates, daily iCloud-style file access",
                        "Power consumers managing multi-Mac / iPhone family clouds",
                        "Distributed-systems engineers, SREs, backup & S3 power users",
                    ],
                    [
                        "**Navigation Tabs**",
                        "3 calm tabs: *Files*, *Sharing*, *Safety & Devices*",
                        "4 tabs: *Spaces*, *Groups*, *Live 3D Hive*, *Settings*",
                        "Full 7 tabs: *Buckets*, *Groups*, *Hive*, *Cortex*, *Immune*, *S3 API*, *Settings*",
                    ],
                    [
                        "**Privacy Lane Copy**",
                        "*Shared Drive*, *Private Lockbox*, *This Mac*",
                        "*Common*, *Private Vault*, *Local Only*",
                        "Raw `StorageVisibility` enums + scope headers (`X-S3Fly-Scope`)",
                    ],
                    [
                        "**Upload Feedback**",
                        "\"Saved 'photo.jpg' safely across your hive\"",
                        "\"Encrypting & distributing across your 10-cell hive\"",
                        "\"AES-256-GCM + RS(6,4) across 10 hosts · BLAKE3 9f3a...\"",
                    ],
                    [
                        "**Exposed Controls**",
                        "Drag-and-drop upload, preview, 5-min share link, guest pass, vault recovery",
                        "Live 3D Metal Honeycomb, Youth Migration, fresh Mac onboarding, LAN passcode",
                        "Bit-rot chaos injection, Macrophage heal, AI Cortex evolve, Ransomware sim, SigV4 curl snippets, bottom status bar",
                    ],
                ],
            ),
            h3("Zero-CDN Embedded Web PWA & Argon2id LAN Passcode (`web_ui.html`, `web_auth.rs`)"),
            p(
                "Not everyone in your house uses a Mac. An iPhone on kitchen Wi-Fi, an "
                "iPad on the couch, or a Windows laptop needs the exact same calm "
                "experience without waiting for an App Store download. S3-Hive bakes "
                "its entire 3,043-line HTML/CSS/Canvas Web UI straight into the Rust "
                "binary via `pub const INDEX_HTML: &str = include_str!(\"web_ui.html\");` "
                "(`crates/s3-fly-server/src/web_ui.rs`). Because it has **zero "
                "external CDN links** (no Google Fonts, no unpkg scripts, no third-party "
                "trackers), `/ui` opens instantly even on a totally offline cabin "
                "Wi-Fi router! Right next to `/ui`, `serve_pwa_manifest` serves a "
                "standard `/ui/manifest.json` (`\"display\": \"standalone\"`) with an "
                "inline SVG honeycomb icon so iOS Safari and Android Chrome can pin "
                "S3-Hive as a full-screen home-screen app. Late at night, anyone can "
                "switch Everyday, Standard, or Pro mode between Apple HIG Daylight and "
                "**Apple Dark Studio** (`body.theme-dark`, `#0d0e12` canvas, `#16181f` "
                "cards) in one click."
            ),
            p(
                "Listening on `0.0.0.0:9000` makes opening `/ui` from your phone super "
                "convenient, though on shared apartment or office Wi-Fi you'll want a "
                "lock on the front door. `WebUiAuth` "
                "(`crates/s3-fly-server/src/web_auth.rs`) keeps security practical: "
                "once you set a passcode, it hashes the secret with a random 128-bit "
                "salt using memory-hard **Argon2id** (`v19`, 16 MiB RAM, 2 iterations) "
                "and saves the hash (`v2:<salt>:<hash>`) to "
                "`<data_dir>/web_ui_passcode.hash` with private `0600` permissions. "
                "Browsing from `localhost` / `127.0.0.1` / `[::1]` stays frictionless "
                "for the Mac's own user, while any other device on Wi-Fi or LAN must "
                "sign in via `POST /_fly/ui/auth/login` to earn an "
                "`HttpOnly; SameSite=Lax` session cookie (`s3fly_ui_session`) or "
                "`X-S3Fly-Token` header verified in constant time."
            ),
            code(
                "rust",
                "Listing 14-4: Localhost-friendly Argon2id LAN passcode authentication (crates/s3-fly-server/src/web_auth.rs)",
                """
pub fn verify_and_issue_token(&self, passcode: &str) -> Option<String> {
    let guard = self.passcode_hash.read();
    let expected = guard.as_deref()?;
    if !verify_passcode_hash(passcode, expected) {
        return None;
    }
    drop(guard);
    let token = format!("s3f-{}", Uuid::new_v4().simple());
    self.sessions.write().insert(token.clone());
    Some(token)
}

pub fn is_localhost_request(headers: &HeaderMap) -> bool {
    let host = headers.get("host").and_then(|v| v.to_str().ok())
        .unwrap_or("").to_ascii_lowercase();
    let host_only = host.split(':').next().unwrap_or("");
    matches!(host_only, "127.0.0.1" | "localhost" | "[::1]" | "::1" | "")
}

pub fn is_authorized(&self, headers: &HeaderMap) -> bool {
    if !self.is_enabled() {
        return true;
    }
    if Self::is_localhost_request(headers) {
        return true;
    }
    if let Some(tok) = extract_token(headers) {
        return self.sessions.read().contains(&tok);
    }
    false
}
                """,
            ),
            note(
                "Zero-Flicker HTML5 Canvas Scaling",
                "If you peek at Test #14 in S3-Hive's E2E suite "
                "(`scripts/docker_e2e_test.py`), you'll spot a quirky check asserting "
                "`\"c.dataset.h\" in html` and `\"getAttribute('height')\" not in html`. "
                "Early browser builds flickered subtly on high-DPI Retina iPhones "
                "every 2 seconds whenever telemetry refreshed, because re-reading the "
                "DOM `height` attribute compounded scaling by `window.devicePixelRatio`. "
                "Storing the logical CSS height once in `dataset.h` eliminated the "
                "flicker completely, keeping the Web UI's isometric honeycomb just as "
                "steady as the native Apple Metal canvas.",
            ),
        ],
    }


def chapter_15() -> dict:
    return {
        "part": 4,
        "number": 15,
        "title": "S3-Hive v3: Availability-Aware Swarms, Local Repair & Deterministic Simulation",
        "epigraph": (
            "A storage design that looks brilliant on a whiteboard still has to survive "
            "a hundred sleeping phones, a tripped breaker in the garage, and a liar on the wire.",
            "S3-Hive v3 Engineering Notes",
        ),
        "summary": (
            "Real personal fleets never behave like tidy cloud server racks. Phones sleep "
            "in pockets, laptops close their lids on airplanes, home uploads crawl, and "
            "families save duplicate copies of the exact same photo library across three "
            "devices. This chapter walks through the S3-Hive v3 architecture upgrades: "
            "availability-aware shard placement driven directly by Poisson-Binomial math, "
            "intelligent per-object hybrid redundancy, Azure-style Local Reconstruction "
            "Codes (LRC) with TotalRecall risk-based lazy repair, vault-scoped FastCDC "
            "deduplication and pre-encryption compression, dynamic mobile storage roles, "
            "a constrained multi-objective Cortex optimizer, eight protocol security "
            "hardenings, and a FoundationDB-style deterministic simulator benchmarking "
            "224 devices head-to-head."
        ),
        "blocks": [
            h2("1. Availability-Aware Placement: Sleep Is Not Destruction"),
            p(
                "One of the easiest traps in distributed storage is lumping two very different "
                "events into one bucket: a laptop closing its lid for twenty minutes, and a hard "
                "drive catching fire forever. Classic datacenter stores barely have to tell those "
                "two apart because rack servers stay powered on 99.95% of the year. Inside a real "
                "home swarm, temporary unavailability happens every single hour."
            ),
            p(
                "Picture a typical family fleet of six machines: a home NAS running 99% of the "
                "time, a gaming PC awake 95% of the day, a MacBook open 65% of the time, an Android "
                "phone reachable 50% of the time, an iPhone reachable 40% of the time, and a tiny "
                "offsite Cloud Witness online 99.9% of the time. Treating all six machines as "
                "identical twins leads straight to either flaky reads or bloated cloud bills."
            ),
            analogy(
                "The Volunteer Fire Station Roster",
                "Imagine scheduling volunteers to cover a neighborhood fire truck that needs at "
                "least three crew members on duty to roll out. You would never schedule three "
                "part-time commuters who are only in town half the week and call it a day. You "
                "anchor the roster with one or two neighbors who work from home full-time, fill "
                "the backup slots with part-timers, and pay an on-call contractor only if the "
                "combined odds of fielding three people drop below your safety target. S3-Hive v3 "
                "does the exact same math on every single write."
            ),
            p(
                "In S3-Hive v3, `evaluate_poisson_binomial_read_availability` inside "
                "`crates/s3-fly-core/src/durability.rs` no longer just prints an informational "
                "number on a dashboard. It directly drives shard selection inside "
                "`select_availability_aware_nodes` (`crates/s3-fly-core/src/placement.rs`) and "
                "`plan_availability_aware_storage`. First, the planner spreads shards across "
                "local Anchor and Mobile peers in distinct physical zones to keep cloud spending "
                "at zero. Then it runs exact Poisson-Binomial dynamic programming to calculate "
                "`P(online >= k)` across that chosen peer set. Only if the local set falls short "
                "of the user's availability target does it swap the least-available local slot "
                "for the cheapest offsite Cloud Witness, stopping the instant the target is met."
            ),
            table(
                "Table 15-1: Homogeneous vs. Heterogeneous Read Availability Check (RS(3,3) across 6 peers)",
                ["Fleet Configuration", "Online Probabilities", "Read Avail P(>=3)", "Disk / 100 GB", "Key Insight"],
                [
                    ["Homogeneous 80% peers", "6 x 80.0%", "98.3040%", "200.0 GB", "Clean baseline for interactive sliders"],
                    ["Mixed Home Fleet", "99.9%, 99%, 95%, 65%, 50%, 40%", "99.46%+", "200.0 GB", "NAS + PC + Cloud anchor read quorum cleanly"],
                    ["All Sleeping Laptops", "6 x 60.0%", "82.08%", "200.0 GB", "Unusable without Anchor or Cloud Witness"],
                ],
            ),
            h2("2. Intelligent Hybrid Redundancy: Stop Forcing Every File Into One Mold"),
            p(
                "Reed-Solomon erasure coding shines on a 2 GB 4K home video, cutting disk use from "
                "6 GB under 3x mirroring down to 3.3 GB. On a 4 KB Markdown shopping list that gets "
                "edited twenty times an afternoon, chopping the file into ten tiny pieces across "
                "ten hosts burns CPU and network round-trips for almost zero disk savings."
            ),
            p(
                "S3-Hive v3 introduces `classify_object` and `select_hybrid_strategy` in "
                "`crates/s3-fly-core/src/redundancy.rs`. Every file picks its own redundancy "
                "strategy automatically, and `evaluate_lifecycle_transition` lets an object "
                "change strategies quietly over its lifetime without bothering the user."
            ),
            table(
                "Table 15-2: Per-Object Hybrid Redundancy Policy (crates/s3-fly-core/src/redundancy.rs)",
                ["Object Class", "Selected Strategy", "Lifecycle Behavior"],
                [
                    ["SmallHot (<= 64 KiB or hot <= 256 KiB)", "Replication(3x)", "Sub-millisecond direct reads, zero RS decode overhead"],
                    ["MutableActive (>= 3 recent edits)", "Replication(3x) -> LRC(6,2,2)", "Fast overwrites at first; compacts by 44% after 7 calm days"],
                    ["LargeVideo & Standard", "LRC(6,2,2) (1.67x)", "O(1) HTTP 206 seek + 50% lower residential repair traffic"],
                    ["ArchivedMedia (>= 30d cold)", "LRC(12,2,2) (1.33x)", "Maximum storage density for long-term family photo vaults"],
                    ["CriticalDocument / PrivateVault", "RS(6,4) + Cloud Witness", "Strict offsite zone guarantee plus full zero-knowledge sealing"],
                    ["Temporary / Scratch (`tmp/`, `.part`)", "Replication(2x)", "Minimal disk and bandwidth footprint"],
                ],
            ),
            h2("3. Cutting Residential Repair Traffic in Half with Azure-Style LRC & Lazy Repair"),
            p(
                "Home internet links are famously lopsided: you might have 500 Mbps download and "
                "only 25 Mbps upload. Under classic `RS(6, 4)`, losing a single 1 GB data shard on "
                "one machine forces the Macrophage healer to pull 6 GB from six surviving peers "
                "just to rebuild that single missing 1 GB shard."
            ),
            p(
                "Inspired by Microsoft Azure Storage's Local Reconstruction Codes (Huang et al., "
                "USENIX ATC 2012), `crates/s3-fly-core/src/lrc.rs` implements real byte-exact "
                "`LRC(k, l, g)` over `GF(2^8)`. Take `LRC(6, 2, 2)`: it uses the exact same 10 "
                "shards and 1.67x disk overhead as `RS(6, 4)`, yet splits the 6 data shards into "
                "two local groups of 3 (`[D0, D1, D2 -> L0]` and `[D3, D4, D5 -> L1]`), backed by "
                "two global Reed-Solomon parities (`G0, G1`). Repairing any single missing data "
                "shard now reads only 3 local shards instead of 6, cutting repair traffic by 50%."
            ),
            code(
                "Listing 15-1: Local XOR single-shard repair reading only k/l shards (crates/s3-fly-core/src/lrc.rs)",
                "rust",
                """pub fn repair_single_shard_local(
    profile: LrcProfile,
    missing_idx: usize,
    shards: &[Option<Vec<u8>>],
) -> Result<(Vec<u8>, usize)> {
    let group_idx = if missing_idx < profile.data_shards {
        profile.group_for_data_shard(missing_idx).unwrap()
    } else {
        missing_idx - profile.data_shards
    };
    let mut group_slots = profile.local_group_members(group_idx);
    group_slots.push(profile.local_parity_index(group_idx));

    let mut recovered = vec![0u8; shard_size];
    let mut reads = 0usize;
    for &idx in &group_slots {
        if idx != missing_idx {
            xor_into(&mut recovered, shards[idx].as_ref().unwrap());
            reads += 1; // Only 3 reads for LRC(6,2,2) instead of 6!
        }
    }
    Ok((recovered, reads))
}""",
            ),
            p(
                "Even better, S3-Hive v3 pairs LRC with TotalRecall-style risk-based lazy repair "
                "inside `HiveOrganism::heal_swarm`. When a laptop closes its lid and enters the "
                "`Dormant` role, the healer checks two facts before spending a single byte of "
                "upload bandwidth: first, is the peer still inside the optimizer's grace window "
                "(30 minutes to 2 hours depending on parity depth)? Second, do more than `k` "
                "healthy shards still survive elsewhere? If both are yes, S3-Hive simply waits. "
                "When the laptop wakes up twenty minutes later, its shards are still right where "
                "we left them, and zero gigabytes were wasted rebuilding them."
            ),
            h2("4. Vault-Scoped FastCDC Deduplication & Compression Before Encryption"),
            p(
                "Families rarely store neatly de-duplicated folders. Mom's MacBook, Dad's NAS "
                "backup, and a shared vacation drive often hold three copies of the exact same "
                "100 GB photo archive, sometimes with small metadata edits tacked onto the front "
                "of files. Fixed 4 MiB chunk boundaries break completely if you insert even 10 "
                "bytes at the beginning of a file, because every later block shifts out of alignment."
            ),
            p(
                "Inside `crates/s3-fly-core/src/dedup.rs`, S3-Hive v3 adds FastCDC (Xia et al., "
                "USENIX ATC 2016) using a fast 256-entry Gear rolling hash with normalized "
                "cut-point masks (`mask_s` and `mask_l`). Because boundaries depend on the bytes "
                "themselves rather than fixed offsets, inserting a header at the front of a file "
                "only alters the very first chunk; every chunk after it snaps right back into sync."
            ),
            warning(
                "Never Deduplicate Across Unauthorized Vaults",
                "Naive global deduplication leaks whether another user owns a specific file "
                "(the classic confirmation-of-a-file side channel). S3-Hive v3 derives a separate "
                "keyed BLAKE3 deduplication key per vault (`vault_scoped_chunk_id`), so two "
                "different vaults uploading the exact same tax PDF produce completely unrelated "
                "chunk IDs and never share references."
            ),
            p(
                "Right alongside FastCDC, S3-Hive v3 compresses compressible payloads (JSON, logs, "
                "source code, documents) using fast zlib *before* AES-256-GCM encryption "
                "(`compress_before_encrypt`). Because encrypted ciphertext looks like pure random "
                "noise, compressing after encryption accomplishes nothing. Compressing before "
                "encryption shrinks text and JSON by 50% to 80%, while an automatic guard skips "
                "already-compressed formats like JPEG, HEIC, MP4, and ZIP so CPU is never wasted."
            ),
            h2("5. Turning Phones Into Dynamic Opportunistic Storage Peers"),
            p(
                "Earlier versions of S3-Hive played it safe by locking every phone to `ClientOnly` "
                "mode. That prevented sleeping phones from triggering repair storms, yet left "
                "hundreds of gigabytes of fast smartphone flash storage completely unused while "
                "sitting plugged into a nightstand charger for eight hours every night."
            ),
            p(
                "S3-Hive v3 replaces that binary switch with six dynamic `StorageRole` states in "
                "`crates/s3-fly-core/src/device.rs`: `Anchor` (always-on desktops and NAS servers), "
                "`Mobile` (phones storing encrypted shards opportunistically while charging or "
                "foreground-active), `Dormant` (temporarily unreachable peers that safely retain "
                "existing shards during lazy-repair grace windows), `CloudWitness`, `EdgeCache`, "
                "and `ClientOnly`. Importantly, S3-Hive never pretends iOS or Android will let a "
                "background daemon run forever; phones contribute capacity strictly inside real "
                "OS power and foreground boundaries via `update_mobile_state`."
            ),
            h2("6. Upgrading the AI Cortex Into a Constrained Multi-Objective Optimizer"),
            p(
                "Pure trial-and-error machine learning works nicely for tuning cache sizes, but "
                "you should never let an exploratory bandit gamble with your family photos by "
                "trying out a reckless low-durability setting just to see what happens. In "
                "`crates/s3-fly-cortex/src/optimizer.rs`, S3-Hive v3 reframes storage decisions "
                "as a strict constrained optimization problem."
            ),
            eq(
                "min  C_cloud + alpha * C_storage + beta * C_energy + gamma * C_network   "
                "subject to   P(loss) <= epsilon,   P(read) >= A_target,   L_p99 <= L_target",
                "Constrained multi-objective formulation enforced by solve_constrained_optimization in s3-fly-cortex.",
            ),
            p(
                "Hard deterministic safety invariants lock the feasible region first: any profile "
                "whose Markov loss probability exceeds `epsilon` or whose exact Poisson-Binomial "
                "read availability falls below `A_target` is rejected immediately. Within that "
                "verified safe set, the solver minimizes monthly cloud spend, disk amplification, "
                "active device energy, and repair/hedge network traffic, automatically selecting "
                "the exact minimum Cloud Witness shard count, LRC layout, lazy-repair grace "
                "window, and hedged read fanout."
            ),
            h2("7. Eight Protocol Security & Distributed Correctness Hardenings"),
            p(
                "Offline-friendly HLC CRDT catalogs shine for normal photo uploads and folder "
                "sync, yet adversarial peers and destructive operations demand tighter armor. "
                "S3-Hive v3 adds eight concrete defenses across `crates/s3-fly-core/src/security.rs` "
                "and `crates/s3-fly-storage/src/v3_store.rs`:"
            ),
            bullets([
                "**Immutable WORM Recovery Snapshots (`SnapshotStore`)**: Lock point-in-time bucket states until `locked_until`, refusing deletion and pinning referenced shards against GC so ransomware wipes roll back cleanly with one click.",
                "**Shamir `(t, n)` Threshold Vault Recovery (`shamir_split` / `shamir_reconstruct`)**: Splits the 16-word Personal Vault phrase over `GF(2^8)` across family guardians (such as 2-of-3 or 3-of-5) so losing one laptop never locks a vault forever.",
                "**Replay-Resistant Peer Auth (`ReplayGuard`)**: Rejects captured peer RPCs using a ±60-second timestamp window, single-use nonce cache, and keyed BLAKE3 MAC covering method, path, timestamp, nonce, and body digest.",
                "**Ed25519 Signed Storage Manifests (`SignedManifest`)**: Signs every canonical `ObjectMetadata` manifest with `ed25519-dalek` so unauthorized peers cannot forge or silently tamper with object records.",
                "**Cryptographic Proof of Retrievability (`PorChallenge` / `PorResponse`)**: Probes random byte windows on remote shards using a fresh nonce, verifying honest on-disk storage in 64 bytes of wire proof and quarantining cheaters via `s3-fly-immune`.",
                "**Per-Device Capability ACLs (`DeviceCapability`)**: Restricts compromised member devices to specific buckets and verbs (`Read`, `Write`, `Delete`, `RotateKeys`, `AdminMembership`).",
                "**Causally Stable Garbage Collection (`CausalGcTracker`)**: Tracks each peer's synced HLC watermark and refuses to delete unreferenced shards while a dormant laptop may still hold references to them.",
                "**Quorum Consensus for Critical Ops (`QuorumConsensusLog`)**: Protects membership changes, key epoch rotations, and destructive deletes behind monotonic epoch-numbered `floor(N/2) + 1` Ed25519-signed Anchor approvals.",
            ]),
            h2("8. Proving It All in the 224-Node Deterministic Simulation Lab"),
            p(
                "Building clever algorithms is easy; proving they hold up together under simultaneous "
                "partitions, garage power cuts, dying drives, lying peers, and skewed clocks is the "
                "real test. Taking inspiration from FoundationDB's famous deterministic simulation "
                "engine, S3-Hive v3 ships a dedicated `s3-fly-sim` crate driven solely by a seeded "
                "`ChaCha8Rng` and a virtual discrete clock. Run the same seed twice on macOS or Linux "
                "and you get a bit-for-bit identical trace."
            ),
            p(
                "Using `cargo run -p s3-fly-sim -- --seed 42`, we replayed 15 simulated days across "
                "224 heterogeneous nodes (100 phones, 100 laptops, 20 NAS anchors, and 4 Cloud "
                "Witnesses) injected with 23 network partitions, 17 correlated zone power outages, "
                "3 permanent disk deaths, 7 Byzantine malicious peers, and ±4,500 ms of clock skew. "
                "All three storage architectures ran on the exact same fault schedule and object workload."
            ),
            fig(
                "assets/charts/chart_06_v3_deterministic_lab.png",
                "Head-to-head deterministic simulation (s3-fly-sim, seed=42, 224 nodes over 15 simulated days): "
                "S3-Hive v3 Adaptive achieves the highest read availability (99.959%), slashes residential repair "
                "traffic by 93.3% relative to static RS(6,4), and cuts physical disk footprint by 60.1% compared to 3x replication.",
            ),
            table(
                "Table 15-3: Reproducible 224-Node Deterministic Simulation Results (seed=42, 15 days)",
                ["Architecture", "Data Loss", "Read Avail", "Repair Traffic", "Storage Amp", "p99 Latency", "Energy (Wh/d)", "Meta Errors"],
                [
                    ["MeshHold-Style Replication (3x)", "0.0000%", "99.873%", "3,034.3 GB", "3.00x", "7.2 ms", "2,101 Wh", "0"],
                    ["Static Reed-Solomon RS(6,4)", "0.0000%", "99.340%", "5,804.8 GB", "1.67x", "12.8 ms", "2,249 Wh", "0"],
                    ["S3-Hive v3 Adaptive (Hybrid+LRC+Lazy+Dedup)", "0.0000%", "99.959%", "391.4 GB", "1.20x", "9.9 ms", "1,960 Wh", "0"],
                ],
            ),
            clever(
                "Why S3-Hive v3 Beats Both Pure Replication and Static RS at the Same Time",
                "Look closely at Table 15-3. Pure 3x replication delivers fast reads but pays a "
                "brutal 3.00x disk penalty and burns 3 TB of repair traffic. Static RS(6,4) trims "
                "disk use to 1.67x, yet drops read availability to 99.340% on sleeping fleets and "
                "explodes residential repair bandwidth to 5.8 TB because every missing shard reads "
                "six surviving shards eagerly. By combining availability-aware placement, hybrid "
                "Replication/LRC(6,2,2), TotalRecall lazy repair (4,540 unnecessary rebuilds "
                "skipped), LRC local healing (896 half-bandwidth repairs), vault-scoped FastCDC "
                "dedup, and pre-encryption compression, S3-Hive v3 achieves 99.959% read "
                "availability, 1.20x physical storage footprint, and just 391.4 GB of repair traffic "
                "(a 93.3% reduction versus static RS) with zero metadata errors."
            ),
        ],
    }


def appendix_a() -> dict:
    return {
        "part": 5,
        "part_title": "Appendices & Operational Reference",
        "part_subtitle": (
            "Complete API contracts, Docker chaos testing playbooks, security "
            "threat modeling, and bio-distributed glossary."
        ),
        "number": "A",
        "title": "Complete S3 REST, /_fly/* Control & /_peer/* Wire API Reference",
        "epigraph": (
            "Good architectures are explained in chapters; great operations depend "
            "on an accurate wire contract you can grep at 2:00 AM.",
            "S3-Hive Operational Reference",
        ),
        "summary": (
            "This appendix lists every HTTP route, custom header, peer RPC "
            "contract, CLI flag, and `S3_HIVE_*` environment variable exposed by "
            "`s3-fly-server` (`crates/s3-fly-server/src/router.rs` and `main.rs`) "
            "and `s3-fly-swarm` (`p2p.rs`). Bookmark it whenever you're wiring up "
            "scripts, backups, or deployments."
        ),
        "blocks": [
            h2("AWS S3 REST XML API Endpoints"),
            p(
                "All S3 routes use clean path-style URLs "
                "(`http://<host>:<port>/<bucket>/<key>`). They allow request bodies up "
                "to 2 GiB, support CORS, run through the Immune token-bucket rate "
                "limiter, and verify AWS SigV4 (`AWS4-HMAC-SHA256`) headers or "
                "presigned query links."
            ),
            table(
                "Table A-1: AWS S3-Compatible Service, Bucket, Object & Multipart Endpoints",
                ["Method & Path", "Query / Header Trigger", "Status & Response Contract"],
                [
                    [
                        "`GET /`",
                        "No query + `Accept: text/html` vs. S3 client",
                        "`307` redirect to `/ui` for browsers; `200` `<ListAllMyBucketsResult>` XML for S3 clients",
                    ],
                    [
                        "`PUT /{bucket}`",
                        "Standard bucket creation",
                        "`200 OK` with `location: /{bucket}` (creates Common bucket)",
                    ],
                    [
                        "`DELETE /{bucket}`",
                        "Bucket must be empty",
                        "`204 No Content` (or `409 BucketNotEmpty`)",
                    ],
                    [
                        "`HEAD /{bucket}`",
                        "Bucket existence & metadata probe",
                        "`200 OK` with `x-amz-bucket-region` and `x-fly-erasure-profile`",
                    ],
                    [
                        "`GET /{bucket}`",
                        "`prefix`, `delimiter`, `max-keys` (default 1000), `continuation-token` / `marker`",
                        "`200` `<ListBucketResult>` XML (`ListObjectsV2`) with `<Contents>` & `<CommonPrefixes>`",
                    ],
                    [
                        "`GET / PUT /{bucket}?versioning`",
                        "`<VersioningConfiguration><Status>Enabled|Suspended</Status></VersioningConfiguration>`",
                        "`200` `<VersioningConfiguration>` XML / `200 OK`",
                    ],
                    [
                        "`GET / PUT / DELETE /{bucket}?encryption`",
                        "`<SSEAlgorithm>AES256</SSEAlgorithm>`",
                        "`200` `<ServerSideEncryptionConfiguration>` / `200 OK` / `204`",
                    ],
                    [
                        "`GET / PUT / DELETE /{bucket}?lifecycle`",
                        "`<LifecycleConfiguration>` (`ID`, `Prefix`, `Status`, `Days`, `NoncurrentDays`)",
                        "`200` XML / `200 OK` / `204 No Content`",
                    ],
                    [
                        "`GET / PUT / DELETE /{bucket}?tagging`",
                        "`<Tagging><TagSet><Tag><Key>...</Key><Value>...</Value></Tag></TagSet></Tagging>`",
                        "`200` XML / `204 No Content`",
                    ],
                    [
                        "`GET / PUT / DELETE /{bucket}?policy`",
                        "Raw JSON bucket policy document",
                        "`200 application/json` / `204 No Content`",
                    ],
                    [
                        "`GET / PUT / DELETE /{bucket}?cors`",
                        "`<CORSConfiguration>` (`AllowedOrigin`, `AllowedMethod`, `AllowedHeader`, `ExposeHeader`, `MaxAgeSeconds`)",
                        "`200` XML / `200 OK` / `204 No Content`",
                    ],
                    [
                        "`GET /{bucket}?versions`",
                        "Optional `prefix`",
                        "`200` `<ListVersionsResult>` XML (`<Version>` and `<DeleteMarker>` entries)",
                    ],
                    [
                        "`GET /{bucket}?uploads`",
                        "List active multipart uploads",
                        "`200` `<ListMultipartUploadsResult>` XML",
                    ],
                    [
                        "`POST /{bucket}?delete`",
                        "Batch delete XML containing `<Key>` elements",
                        "`200` `<DeleteResult>` XML listing deleted keys",
                    ],
                    [
                        "`PUT /{bucket}/{*key}`",
                        "Optional `x-amz-copy-source`, `x-amz-meta-*`, `x-s3fly-scope` / `?scope=`",
                        "`200` `<CopyObjectResult>` (on copy) or `200 OK` with `etag`, `x-amz-version-id`, `x-fly-*`, `x-amz-server-side-encryption`",
                    ],
                    [
                        "`GET /{bucket}/{*key}`",
                        "`Range: bytes=s-e`, `If-None-Match`, `If-Match`, `?versionId=`, `?download`, `?response-content-disposition=`",
                        "`206 Partial Content` (+ `x-hive-stripes-decoded`), `304`, `412`, or `200 OK` with object bytes & headers",
                    ],
                    [
                        "`HEAD /{bucket}/{*key}`",
                        "Optional `?versionId=`, `?download`",
                        "`200 OK` with `content-length`, `etag`, `accept-ranges: bytes`, `x-fly-*`, `x-amz-meta-*`",
                    ],
                    [
                        "`DELETE /{bucket}/{*key}`",
                        "Optional `?versionId=` (blocked `403` for Pollinator guests)",
                        "`204 No Content` with `x-amz-delete-marker` & `x-amz-version-id` when versioned",
                    ],
                    [
                        "`GET / PUT / DELETE /{bucket}/{*key}?tagging`",
                        "Object-level `<Tagging>` XML + optional `?versionId=`",
                        "`200` XML / `200 OK` / `204 No Content`",
                    ],
                    [
                        "`POST /{bucket}/{*key}?uploads`",
                        "Initiate streaming multipart upload (`content-type`, `x-amz-meta-*`)",
                        "`200` `<InitiateMultipartUploadResult>` with `<UploadId>`",
                    ],
                    [
                        "`PUT / POST / DELETE / GET /{bucket}/{*key}?uploadId=U`",
                        "`PUT` requires `?partNumber=N`; `POST` body is `<CompleteMultipartUpload>`",
                        "`PUT`: `200` + `etag`; `POST`: `200` `<CompleteMultipartUploadResult>`; `DELETE`: `204`; `GET`: `<ListPartsResult>`",
                    ],
                ],
            ),
            h2("Custom `x-fly-*`, `x-hive-*`, `x-s3fly-*` & AWS Headers"),
            p(
                "Alongside standard AWS headers, `s3-fly-server` understands and "
                "emits a small set of custom headers for erasure visibility, privacy "
                "lanes, guest passes, and peer authentication. Table A-2 gives the "
                "full list."
            ),
            table(
                "Table A-2: HTTP Request & Response Headers Recognized or Emitted by `s3-fly-server`",
                ["Header Name", "Dir", "Purpose & Value Format"],
                [
                    [
                        "`x-fly-erasure-profile`",
                        "Resp",
                        "Active Reed-Solomon coding label on bucket HEAD or object PUT/GET/HEAD (e.g., `RS(3,2)`, `RS(6,4)`).",
                    ],
                    [
                        "`x-fly-blake3-root`",
                        "Resp",
                        "Hex-encoded 256-bit BLAKE3 Merkle root across all encrypted shards of the object.",
                    ],
                    [
                        "`x-fly-storage-scope`",
                        "Resp",
                        "Effective privacy lane persisted on `PUT` (`common`, `private_vault`, or `local_only`).",
                    ],
                    [
                        "`x-fly-client`",
                        "Req",
                        "Optional client identifier fallback (after `x-forwarded-for`) for Immune rate limiting and ransomware attribution.",
                    ],
                    [
                        "`x-hive-stripes-decoded`",
                        "Resp",
                        "Exact number of 4 MiB stripes decoded to satisfy an HTTP `206` byte-range seek (proves O(1) seek efficiency).",
                    ],
                    [
                        "`x-hive-auth`",
                        "Req",
                        "Mutual cluster peer authentication MAC on `/_peer/*` RPCs (`PEER_AUTH_HEADER`), verified with a 120-second replay window.",
                    ],
                    [
                        "`x-s3fly-scope`",
                        "Req",
                        "Per-object privacy lane override on S3 `PUT` (`common`, `private_vault`, `local_only`; also accepted via `?scope=`).",
                    ],
                    [
                        "`x-s3fly-pass`",
                        "Req",
                        "Pollinator Guest Pass token (`pol-...`; also accepted via `?pass=`) scoping a visitor strictly to permitted `Common` files with zero delete rights.",
                    ],
                    [
                        "`x-s3fly-token`",
                        "Req",
                        "Session token (`s3f-...`) issued by `POST /_fly/ui/auth/login` when LAN Web UI Argon2id passcode is enabled (alternatively sent via `s3fly_ui_session` cookie).",
                    ],
                    [
                        "`x-group-id`, `x-device-id`, `x-group-proof`",
                        "Req",
                        "BitTorrent Swarm Group proof-of-membership triplet authorizing `GET /_peer/torrent/piece/{hash}` when `X-Hive-Auth` is absent.",
                    ],
                    [
                        "`x-amz-*`",
                        "Both",
                        "Standard AWS headers: `x-amz-date`, `x-amz-content-sha256`, `x-amz-copy-source`, `x-amz-meta-*`, `x-amz-version-id`, `x-amz-delete-marker`, `x-amz-server-side-encryption: AES256`, `x-amz-storage-class`, `x-amz-bucket-region`, `x-amz-request-id`.",
                    ],
                ],
            ),
            h2("Organism Control, Telemetry, Witness, Sync, Group & Pollinator API (/_fly/*)"),
            p(
                "All mutating `/_fly/*` routes check `web_auth.is_authorized` whenever "
                "a LAN passcode is set, returning `401 Unauthorized` to remote LAN "
                "browsers until they log in. Routes marked *Viewer-Scoped* accept a "
                "Pollinator Guest Pass via `X-S3Fly-Pass` or `?pass=pol-...` and "
                "filter what the guest can see accordingly."
            ),
            table(
                "Table A-3: Complete `/_fly/*` JSON Control & Web UI Endpoint Reference",
                ["Subsystem", "Method & Route", "Payload / Query & Behavior"],
                [
                    [
                        "**Web UI & Auth**",
                        "`GET /ui`, `GET /ui/manifest.json`",
                        "Serves zero-CDN embedded Aero Hive 3D Web UI HTML and standalone Mobile PWA manifest.",
                    ],
                    [
                        "**Web UI & Auth**",
                        "`GET /_fly/ui/auth/status`",
                        "Returns `{ passcode_enabled, authenticated, is_localhost }`.",
                    ],
                    [
                        "**Web UI & Auth**",
                        "`POST /_fly/ui/auth/login`",
                        "`{ passcode }` -> verifies Argon2id hash in constant time, sets `HttpOnly` cookie + returns `{ ok, token }`.",
                    ],
                    [
                        "**Web UI & Auth**",
                        "`POST /_fly/ui/auth/passcode`",
                        "`{ passcode: string | null }` -> sets new Argon2id LAN passcode or clears passcode when `null`.",
                    ],
                    [
                        "**Identity & Guests**",
                        "`GET /_fly/viewer`, `POST /_fly/viewer/name`",
                        "*Viewer-Scoped*. Inspects current Owner/Pollinator `ViewerContext`, or renames local Bee display name (`{ display_name }`).",
                    ],
                    [
                        "**Identity & Guests**",
                        "`GET / POST /_fly/pollinators`",
                        "Lists active/revoked passes or issues a new pass (`{ guest_name, allowed_buckets?, can_upload_common?, expires_hours? }`). Owner only (`403` for guests).",
                    ],
                    [
                        "**Identity & Guests**",
                        "`POST /_fly/pollinators/{id}/revoke`",
                        "Immediately revokes Pollinator Guest Pass `{id}` (`403` on all subsequent requests).",
                    ],
                    [
                        "**Browser & Vault**",
                        "`GET /_fly/search?q=`",
                        "*Viewer-Scoped*. Instant search across visible buckets, folders, and objects.",
                    ],
                    [
                        "**Browser & Vault**",
                        "`GET / POST /_fly/buckets`",
                        "*Viewer-Scoped* `GET` lists `BucketSummary` lane counts; `POST` creates slugified space (`{ name, visibility?, group_id? }`).",
                    ],
                    [
                        "**Browser & Vault**",
                        "`POST /_fly/buckets/{b}/visibility`, `.../settings`",
                        "Updates space default visibility (`common|private_vault|local_only`) or toggles `{ versioning?, encryption? }`.",
                    ],
                    [
                        "**Browser & Vault**",
                        "`GET /_fly/browse/{b}?prefix=&scope=`",
                        "*Viewer-Scoped*. Folder-folded directory listing with lane counts and `peer_vault_shards_hosted`.",
                    ],
                    [
                        "**Browser & Vault**",
                        "`POST /_fly/folders/{b}`",
                        "`{ path, scope? }` -> creates scoped virtual folder placeholder.",
                    ],
                    [
                        "**Browser & Vault**",
                        "`GET /_fly/preview/{b}/{*key}`",
                        "*Viewer-Scoped*. Reconstructs & decrypts preview metadata / text snippet for UI inspector.",
                    ],
                    [
                        "**Browser & Vault**",
                        "`GET /_fly/presign?bucket=&key=&method=&expires=`",
                        "Generates SigV4 inline `url` and attachment `download_url` (clamped `10..=604800` seconds, default `300`).",
                    ],
                    [
                        "**Browser & Vault**",
                        "`GET /_fly/vault`, `POST /_fly/vault/recover`",
                        "Inspects Personal Vault metadata / 16-word phrase, or restores vault key from `{ phrase }` (`128-bit` Argon2id).",
                    ],
                    [
                        "**Browser & Vault**",
                        "`GET /_fly/p2p`",
                        "Returns `iroh` NodeId, active relay/NAT status, local Web UI URL, and LAN IP Web UI URL.",
                    ],
                    [
                        "**Cluster & Devices**",
                        "`GET /_fly/status`, `GET /_fly/nodes`",
                        "Returns `OrganismStatus` (alive/total nodes, honest correlated durability report, heal totals) and full `NodeInfo` list.",
                    ],
                    [
                        "**Cluster & Devices**",
                        "`POST /_fly/nodes/join`, `POST /_fly/nodes/add-device`",
                        "Joins a remote/virtual peer (`{ id, addr?, zone?, virtual_host? }`) or registers a typed hardware node (`{ name?, device_class?, model_name?, age_years?, zone? }`).",
                    ],
                    [
                        "**Cluster & Devices**",
                        "`POST /_fly/nodes/migrate-youth`",
                        "Triggers Autonomous Youth Migration off aging (`>=4yr`, SMART `>=75%`, disk `>=90%`) hosts onto fresh targets.",
                    ],
                    [
                        "**Cluster & Devices**",
                        "`POST /_fly/nodes/quota`, `POST /_fly/nodes/telemetry`",
                        "Sets local hard disk cap (`{ quota_bytes }`, `0` = unlimited) or triggers live OS disk/uptime probe.",
                    ],
                    [
                        "**Cluster & Devices**",
                        "`POST /_fly/nodes/{id}/smart-wear`, `.../kill`, `.../revive`",
                        "Reports NVMe SMART wear (`{ wear_percent: 0..100 }`), simulates node failure, or revives a Dead/Quarantined node.",
                    ],
                    [
                        "**Cloud Witnesses**",
                        "`GET / POST /_fly/witnesses`, `POST /_fly/witnesses/{id}/remove`",
                        "Lists configured witnesses (with `secret_key` redacted), attaches an encrypted S3 witness (`S3WitnessConfig`, sealed in `witnesses.json`), or detaches one.",
                    ],
                    [
                        "**Folder Sync**",
                        "`GET / POST /_fly/sync-folders`",
                        "Lists all `FolderSyncRule` entries or registers a new bidirectional local folder (`{ local_path, bucket, prefix?, scope? }`).",
                    ],
                    [
                        "**Folder Sync**",
                        "`POST /_fly/sync-folders/{id}/run|toggle|remove`",
                        "Executes an immediate 3-way sync pass (returning `FolderSyncReport`), pauses/resumes (`{ enabled }`), or deletes a rule.",
                    ],
                    [
                        "**Healing, GC & AI**",
                        "`POST /_fly/heal`, `POST /_fly/gc?min_age=0`",
                        "Runs Macrophage parity repair + gossip tick, or safe orphan shard garbage collection (default `min_age=0` manual, `120s` background).",
                    ],
                    [
                        "**Healing, GC & AI**",
                        "`POST /_fly/stripe-size`, `POST /_fly/gossip`, `POST /_fly/cache/clear`",
                        "Updates streaming stripe size (`{ stripe_size_bytes }`), forces an immediate SWIM gossip round, or flushes L1 hot cache.",
                    ],
                    [
                        "**Healing, GC & AI**",
                        "`GET /_fly/cortex`, `POST /_fly/cortex/evolve`",
                        "Inspects `OrganismGenome` & UCB1 bandit arm stats, or runs one evolutionary optimization generation.",
                    ],
                    [
                        "**Healing, GC & AI**",
                        "`GET /_fly/immune`, `GET /_fly/events`, `POST /_fly/chaos/corrupt`",
                        "Inspects `ImmuneStatus` & recent organism events, or flips a byte inside a real local shard on disk for chaos testing.",
                    ],
                    [
                        "**Swarm Groups**",
                        "`GET / POST /_fly/groups`",
                        "Lists `GroupOverview` objects or creates a BitTorrent Swarm Group (`{ name, passphrase?, bucket? }`).",
                    ],
                    [
                        "**Swarm Groups**",
                        "`POST /_fly/groups/join`, `POST /_fly/groups/join-passphrase`",
                        "Joins via `s3fly://join?...` magnet URI (`{ magnet_uri }`) or Argon2id passphrase (`{ name, passphrase, peer_hint? }`).",
                    ],
                    [
                        "**Swarm Groups**",
                        "`GET /_fly/groups/{id}/torrent`, `POST .../sync|devices|revoke`",
                        "Inspects `MetadataTorrent`, forces PEX/piece sync, registers local device (`{ device_name }`), or revokes a compromised device (`{ device_id }`) rotating `key_epoch`.",
                    ],
                ],
            ),
            h2("Authenticated Peer-to-Peer Swarm Mesh RPC (/_peer/* & iroh QUIC v2)"),
            p(
                "Nodes talk to each other using the exact same RPCs whether they're "
                "sitting side-by-side over LAN HTTP (`/_peer/*`) or punching through "
                "firewalls over `iroh 1.6` QUIC (`ALPN = \"s3-hive/p2p/2\"`, 4-byte "
                "wire magic `SH\\x02\\x00`, 4-byte big-endian length prefix, and a "
                "`postcard` binary body up to `64 MiB`). Any HTTP peer call missing a "
                "valid `X-Hive-Auth` MAC (computed over `method`, `path`, "
                "`blake3(body)`, and a timestamp within +/-120 seconds) gets rejected "
                "immediately with `401 Unauthorized`."
            ),
            table(
                "Table A-4: Peer-to-Peer Mesh HTTP & `iroh` QUIC v2 Wire RPC Contracts",
                ["HTTP Endpoint", "QUIC v2 `P2pRequest`", "Authentication", "Behavior"],
                [
                    [
                        "`GET /_peer/ping`",
                        "`Ping { auth_tag }`",
                        "`X-Hive-Auth` MAC",
                        "SWIM liveness heartbeat; returns `200` with remote `local_node_id` (or `P2pResponse::Pong`).",
                    ],
                    [
                        "`PUT /_peer/shard/{hash}?heal=0|1`",
                        "`PutShard { hash, heal, auth_tag, bytes }`",
                        "`X-Hive-Auth` MAC",
                        "Writes an encrypted Reed-Solomon shard into remote `DiskShardStore`; `heal=1` invokes `overwrite_healed_shard` to repair bit-rot.",
                    ],
                    [
                        "`GET /_peer/shard/{hash}`",
                        "`GetShard { hash, auth_tag }`",
                        "`X-Hive-Auth` MAC",
                        "Returns raw on-disk shard bytes (`200` or `404`) so caller verifies BLAKE3 integrity and detects Byzantine tampering.",
                    ],
                    [
                        "`POST /_peer/gossip`",
                        "`Gossip { auth_tag, msg_json }`",
                        "`X-Hive-Auth` MAC",
                        "Merges incoming delta `GossipMessage` (SWIM memberships, HLC catalog deltas, bucket digests) and returns reciprocal delta reply.",
                    ],
                    [
                        "`POST /_peer/torrent/handshake`",
                        "`Handshake(TorrentHandshakeReq)`",
                        "Group `join_proof`",
                        "Authenticates a joining Swarm Group device and exchanges `MetadataTorrent` manifest + peer endpoints.",
                    ],
                    [
                        "`POST /_peer/torrent/sync`",
                        "`Sync(TorrentSyncMsg)`",
                        "Group `join_proof`",
                        "Exchanges BitTorrent PEX peer lists, piece bitfields, and key-epoch updates.",
                    ],
                    [
                        "`GET /_peer/torrent/piece/{hash}`",
                        "`GetPiece` / `PutPiece`",
                        "`X-Hive-Auth` OR `x-group-id` + `x-device-id` + `x-group-proof`",
                        "Fetches (or pushes over QUIC) an encrypted group content piece across NAT or LAN (`401` if unauthenticated).",
                    ],
                ],
            ),
            h2("s3-fly-node CLI Flags & S3_HIVE_* Environment Variables"),
            p(
                "Every command-line flag in `crates/s3-fly-server/src/main.rs` has a "
                "matching `S3_HIVE_*` environment variable, so configuring Docker "
                "Compose, systemd units, or Kubernetes pods stays clean and readable. "
                "If both are set, the CLI flag always wins."
            ),
            table(
                "Table A-5: Complete `s3-fly-node` Command-Line Flag & Environment Variable Reference",
                ["CLI Flag", "Environment Variable", "Default", "Operational Meaning"],
                [
                    ["`--node-id`", "`S3_HIVE_NODE_ID`", "random, saved in the data folder", "Unique Bee host identifier in the swarm."],
                    ["`--bind`", "`S3_HIVE_BIND`", "`0.0.0.0:9000`", "TCP bind address for S3 API, `/_fly/*`, `/_peer/*`, and `/ui`."],
                    ["`--advertise-addr`", "`S3_HIVE_ADVERTISE_ADDR`", "`http://<bind>`", "Reachable peer URL advertised during SWIM gossip (e.g., `http://hive-node-1:9000`)."],
                    ["`--zone`", "`S3_HIVE_ZONE`", "`az-alpha`", "Availability zone / physical failure domain label used by HRW placement & durability math."],
                    ["`--data-dir`", "`S3_HIVE_DATA_DIR`", "`./.s3-fly-data`", "Local directory storing `catalog.redb`, disk shards, sealed keystores, and `folder_sync.json`."],
                    ["`--virtual-peers`", "`S3_HIVE_VIRTUAL_PEERS`", "`9`", "Local simulated hosts spawned on disk (`0` for real multi-host / Docker clusters)."],
                    ["`--join`", "`S3_HIVE_JOIN`", "None", "Single seed peer URL to bootstrap into an existing hive."],
                    ["`--peers`", "`S3_HIVE_PEERS`", "None", "Comma-separated static peer mesh (`id=http://host:port=zone` or `http://host:port`)."],
                    ["`--join-group`", "`S3_HIVE_JOIN_GROUP`", "None", "BitTorrent Swarm Group magnet URI (`s3fly://join?...`) joined automatically on boot."],
                    ["`--device-class`", "`S3_HIVE_DEVICE_CLASS`", "Auto / `linux_server_nas`", "Hardware tier: `mac_desktop`, `mac_laptop`, `linux_server_nas`, `cloud_witness`, `phone`, `windows_desktop`, `edge_virtual`."],
                    ["`--device-model`", "`S3_HIVE_DEVICE_MODEL`", "Class label", "Human-readable hardware model label (e.g., `Mac Studio M4`)."],
                    ["`--device-age`", "`S3_HIVE_DEVICE_AGE`", "`0.5`", "Estimated hardware age in years (`>=4.0` triggers Youth Migration)."],
                    ["`--erasure-data`", "`S3_HIVE_ERASURE_DATA`", "Auto (`6`)", "Override Reed-Solomon data shard count `k` (must be `>=1`)."],
                    ["`--erasure-parity`", "`S3_HIVE_ERASURE_PARITY`", "Auto (`4`)", "Override Reed-Solomon parity shard count `m` (must be `>=1`)."],
                    ["`--disable-iroh`", "`S3_HIVE_DISABLE_IROH`", "`false`", "Disables external `iroh 1.6` N0 DERP relay startup (useful in offline Docker bridges)."],
                    ["`--storage-quota-mb`", "`S3_HIVE_QUOTA_MB`", "`0` (unlimited)", "Hard local disk storage cap in MiB enforced by `DiskShardStore`."],
                    ["`--stripe-size-kb`", "`S3_HIVE_STRIPE_SIZE_KB`", "`4096` (4 MiB)", "Independent streaming Reed-Solomon stripe size in KiB."],
                    ["`--repair-budget-mbps`", "`S3_HIVE_REPAIR_BUDGET_MBPS`", "`16`", "LEDBAT background Macrophage & Youth Migration bandwidth cap in MiB/s."],
                    ["`--cluster-secret`", "`S3_HIVE_CLUSTER_SECRET`", "`s3-fly-organism-secret`", "Shared cluster secret deriving AES-256-GCM SSE-S3 keys and `X-Hive-Auth` peer MACs. **Always change in production!**"],
                    ["`--access-key`", "`S3_HIVE_ACCESS_KEY`", "`s3flyadmin`", "AWS SigV4 Access Key ID."],
                    ["`--secret-key`", "`S3_HIVE_SECRET_KEY`", "`s3flysecretkey`", "AWS SigV4 Secret Access Key. **Always rotate in production!**"],
                    ["`--require-s3-auth`", "`S3_HIVE_REQUIRE_S3_AUTH`", "`false`", "Enforces mandatory AWS SigV4 header or presigned URL on all S3 requests (`403` otherwise)."],
                    ["`--sync-folder`", "`S3_HIVE_SYNC_FOLDER`", "Empty (repeatable)", "Auto-register bidirectional folder sync (`local_path:bucket[:scope[:prefix]]`; comma-separated in env)."],
                    ["`--s3-witness`", "`S3_HIVE_S3_WITNESS`", "Empty (repeatable)", "Auto-attach encrypted S3 Cloud Witness (`id|endpoint|bucket|ak|sk[|region][|zone][|prefix]`)."],
                ],
            ),
        ],
    }


def appendix_b() -> dict:
    return {
        "part": 5,
        "part_title": "Appendices & Operational Reference",
        "part_subtitle": (
            "Complete API contracts, Docker chaos testing playbooks, security "
            "threat modeling, and bio-distributed glossary."
        ),
        "number": "B",
        "title": "Running & Chaos-Testing the Live 5-Node Docker Cluster",
        "epigraph": (
            "Durability that has never survived `docker kill` and a flipped byte on "
            "a live filesystem is just a guess.",
            "S3-Hive Verification Playbook",
        ),
        "summary": (
            "Unit tests prove individual functions work; pulling the plug on real "
            "containers proves the living cluster holds together. This appendix "
            "walks you through S3-Hive's 5-container Docker Compose lab "
            "(`docker-compose.yml`), all 22 live checks in "
            "`scripts/docker_e2e_test.py`, hands-on chaos drills you can run "
            "yourself, and ready-to-paste recipes for `aws s3`, `restic`, and "
            "`rclone`."
        ),
        "blocks": [
            h2("Topology of the 5-Container Mixed-Hardware Cluster (docker-compose.yml)"),
            p(
                "While quick local experiments often run with `--virtual-peers 9` on "
                "one machine, the repository's `docker-compose.yml` spins up **five "
                "real, separately networked Linux containers** (`s3hive-node-1` "
                "through `s3hive-node-5`) with `S3_HIVE_VIRTUAL_PEERS: \"0\"`. Every "
                "shard upload, SWIM gossip ping, Youth Migration move, and Macrophage "
                "repair crosses a genuine Docker bridge network (`s3hive-net`) using "
                "mutual `X-Hive-Auth` MACs, and writes to five separate Docker volumes "
                "(`hive-data-1`..`hive-data-5`)."
            ),
            p(
                "Configured for `RS(3,2)` (`S3_HIVE_ERASURE_DATA: \"3\"`, "
                "`S3_HIVE_ERASURE_PARITY: \"2\"`) across five distinct zones (`az-1` "
                "through `az-5`), the cluster can lose **two whole containers at the "
                "same time** without dropping a single byte or failing reads or "
                "writes. Better yet, the five containers model a realistic mixed-age "
                "home or small-studio fleet:"
            ),
            table(
                "Table B-1: Mixed-Hardware 5-Container Docker Lab Topology (`docker-compose.yml`)",
                ["Container & Host Port", "Zone", "Device Class & Model", "Age", "Strategic Role in Chaos Lab"],
                [
                    ["`s3hive-node-1` (`:9101`)", "`az-1`", "`mac_desktop` · Mac Studio M4", "`0.3 yr`", "Primary S3 gateway, Prime Youth Migration target, host for sync & witness tests."],
                    ["`s3hive-node-2` (`:9102`)", "`az-2`", "`mac_laptop` · MacBook Pro M4", "`0.5 yr`", "Cold-cache cross-container reader, Private Vault recovery target, SMART-wear test target."],
                    ["`s3hive-node-3` (`:9103`)", "`az-3`", "`linux_server_nas` · Home NAS NVMe", "`1.0 yr`", "Bit-rot injection victim (Test #6) and Swarm Group passphrase joiner (Test #10)."],
                    ["`s3hive-node-4` (`:9104`)", "`az-4`", "`cloud_witness` · Cloud Witness EU", "`0.2 yr`", "Gracefully stopped (`docker stop`) during 2/5-dead quorum chaos (Test #4) and acts as SigV4 Cloud Witness endpoint (Test #19)."],
                    ["`s3hive-node-5` (`:9105`)", "`az-5`", "`windows_desktop` · Aging PC 2019", "`6.5 yr`", "Hard-killed (`docker kill`) in Test #3 and intentionally flagged `Aging` (`>=4yr`) to drive live Youth Migration (Test #11)."],
                ],
            ),
            code(
                "text",
                "Listing B-1: Shared RS(3,2) mesh anchor and mixed-hardware node definitions (docker-compose.yml)",
                """
x-common-env: &common-env
  RUST_LOG: info
  S3_HIVE_BIND: "0.0.0.0:9000"
  S3_HIVE_DATA_DIR: "/data"
  S3_HIVE_VIRTUAL_PEERS: "0"
  S3_HIVE_ERASURE_DATA: "3"
  S3_HIVE_ERASURE_PARITY: "2"
  S3_HIVE_DISABLE_IROH: "true"
  S3_HIVE_CLUSTER_SECRET: "s3-hive-docker-5node-secret"
  S3_HIVE_PEERS: "hive-node-1=http://hive-node-1:9000=az-1,..."

services:
  hive-node-1:
    container_name: s3hive-node-1
    ports: ["9101:9000"]
    volumes: ["hive-data-1:/data"]
    environment:
      <<: *common-env
      S3_HIVE_NODE_ID: "hive-node-1"
      S3_HIVE_ADVERTISE_ADDR: "http://hive-node-1:9000"
      S3_HIVE_ZONE: "az-1"
      S3_HIVE_DEVICE_CLASS: "mac_desktop"
      S3_HIVE_DEVICE_MODEL: "Mac Studio M4"
      S3_HIVE_DEVICE_AGE: "0.3"
  # ... hive-node-2..4 (MacBook Pro M4, Home NAS NVMe, Cloud Witness EU)
  hive-node-5:
    container_name: s3hive-node-5
    ports: ["9105:9000"]
    environment:
      <<: *common-env
      S3_HIVE_NODE_ID: "hive-node-5"
      S3_HIVE_ZONE: "az-5"
      S3_HIVE_DEVICE_CLASS: "windows_desktop"
      S3_HIVE_DEVICE_MODEL: "Aging PC 2019"
      S3_HIVE_DEVICE_AGE: "6.5"
                """,
            ),
            code(
                "bash",
                "Listing B-2: Launching, inspecting, and tearing down the 5-container RS(3,2) cluster",
                """
# 1. Build the multi-stage Rust release image and launch all 5 containers
docker compose up -d --build

# 2. Verify all 5 nodes are listening on ports 9101..9105
for p in 9101 9102 9103 9104 9105; do
  curl -sf http://127.0.0.1:$p/_fly/status \\
    | jq '{node: .local_node_id, alive: .alive_nodes}'
done

# 3. Run the complete 22-check live chaos & hardening E2E suite
python3 scripts/docker_e2e_test.py

# 4. Open Node 1's Apple HIG Daylight Web UI in your browser
open http://127.0.0.1:9101/ui

# 5. Clean teardown (wipe persistent Docker volumes for a fresh lab)
docker compose down -v
                """,
            ),
            h2("Inside the 22-Check Live Docker E2E & Chaos Suite (docker_e2e_test.py)"),
            p(
                "Instead of faking sockets or pretending nodes crashed in memory, "
                "`scripts/docker_e2e_test.py` runs 22 live end-to-end checks against "
                "the running containers. Between HTTP and SigV4 calls, it executes "
                "real `docker kill`, `docker stop`, `docker start`, and `docker exec` "
                "disk inspections. Every test also clears the L1 RAM cache "
                "(`POST /_fly/cache/clear`) before reading data back, guaranteeing "
                "that reads genuinely pull and reconstruct erasure-coded shards across "
                "the container network."
            ),
            table(
                "Table B-2: Complete 22-Check Live Docker Verification & Chaos Test Matrix",
                ["#", "Test Name", "What It Proves Against Real Containers"],
                [
                    ["**01**", "5-Container Boot & SWIM Mesh", "All 5 nodes converge to `Alive` with mixed hardware profiles (`Mac Studio M4` 0.3yr .. `Aging PC 2019` 6.5yr)."],
                    ["**02**", "Cross-Container RS(3,2) Scatter", "128 KiB random binary PUT on Node 1 places >=1 physical shard on all 5 containers; cold-cache GET on Node 2 matches SHA-256."],
                    ["**03**", "CHAOS: Hard-Kill 1 Container", "`docker kill s3hive-node-5` (SIGKILL) -> Node 3 still reads 128 KiB file & Node 1 accepts new PUTs across 4 survivors."],
                    ["**04**", "CHAOS: Stop 2nd Container (2/5 Dead)", "`docker stop s3hive-node-4` -> with 40% of the cluster dead, Nodes 1, 2, 3 still reconstruct all reads and hit 3/3 write quorum!"],
                    ["**05**", "RECOVERY: SWIM Auto-Revive & Heal", "`docker start` Nodes 4 & 5 -> SWIM automatically revives 5/5 `Alive`, Macrophage `POST /_fly/heal` re-homes shards onto recovered nodes."],
                    ["**06**", "CHAOS: Live Disk Bit-Rot & Repair", "`POST /_fly/chaos/corrupt` flips real shard bytes inside Container 3 -> Node 1 catches BLAKE3 mismatch, bypasses corrupt shard, and heals it."],
                    ["**07**", "Strict Per-File Privacy Lanes", "`Common`, `PrivateVault`, and `LocalOnly` remain strictly isolated; Node 2 hosts opaque Private shards (0 filenames leaked) and never sees `LocalOnly` (`404`)."],
                    ["**08**", "16-Word Private Vault Recovery", "Restoring Node 1's 16-word (128-bit) Argon2id recovery phrase onto Node 2 immediately decrypts `my-passport.txt` and its plaintext."],
                    ["**09**", "Pollinator Guest Passes & Revocation", "Guest pass `pol-...` views & uploads `Common` (attributed `Alex (Pollinator)`), receives `403` on Private/Local/Delete, and revokes instantly."],
                    ["**10**", "BitTorrent Swarm Group Passphrase", "Container 3 joins `Friends Club` via Argon2id passphrase (`honey-amber-2026`), syncs 100% of torrent pieces, and serves decrypted group files."],
                    ["**11**", "Device Weightage & Youth Migration", "`POST /_fly/nodes/migrate-youth` moves live shards over HTTP off 6.5yr `Aging PC 2019` onto younger Macs/NAS/Witness with zero read corruption."],
                    ["**12**", "Multipart + Range 206 + Presign", "3-part ~480 KiB S3 Multipart Upload, `Range: bytes=100-599` HTTP `206`, and SigV4 presigned `attachment` download URL verified."],
                    ["**13**", "Versioning & AI Cortex Evolution", "Enables bucket versioning, retrieves both historical `versionId`s intact, and verifies AI Cortex advances a generation."],
                    ["**14**", "Web UI, PWA & Argon2id Passcode", "Verifies zero-flicker `c.dataset.h` canvas, standalone PWA manifest, and Argon2id LAN passcode blocking remote `Host` (`401` -> `200`)."],
                    ["**15**", "Peer Mutual MAC & Sealed Keystore", "Unauthenticated `/_peer/*` returns `401`; 16-word vault phrase on disk begins with `S3HIVE-SEALED-V2:` (zero plaintext leakage)."],
                    ["**16**", "Multi-Stripe O(1) Range Seek", "64 KiB stripes split 240 KiB into 4 stripes; cold-cache `Range` seek into stripe #2 returns `x-hive-stripes-decoded: 1`!"],
                    ["**17**", "Orphan Shard GC & Key Epoch Rotation", "Deleting an object in a non-versioned bucket + `POST /_fly/gc?min_age=0` reclaims disk shards; revoking a laptop rotates `key_epoch >= 2` while retaining epoch-1 reads."],
                    ["**18**", "`redb`, Correlated Durability & Phone", "Verifies `/data/catalog/catalog.redb` exists (zero `catalog.json`), 5 distinct zones yield `>=8.0` effective nines, and `iPhone 16 Pro` defaults to `storage_eligible: false`."],
                    ["**19**", "Encrypted S3 Cloud Witness (SigV4)", "Attaches Container 4 as an S3 Cloud Witness, verifies `witnesses.json` is `S3HIVE-SEALED-V2:`, redacts `secret_key` in API, and writes opaque `.shard` blobs over SigV4."],
                    ["**20**", "Bidirectional Folder Sync & Conflict", "Syncs `/data/sync-demo` inside Container 1, ignores `.DS_Store`, pulls remote files atomically, and preserves concurrent offline edits as `.sync-conflict-*`."],
                    ["**21**", "Live OS Telemetry & SMART Migration", "Reads live Linux `disk_free_bytes` & `/proc/uptime`; reporting `88%` NVMe SMART wear on young Node 2 flags it aging and triggers Youth Migration."],
                    ["**22**", "Authentic AWS SigV4 & Tamper Check", "Signed `AWS4-HMAC-SHA256` PUT & GET return `200`; flipping 1 hex digit of the signature or mutating 1 body byte returns `403`."],
                ],
            ),
            h3("Interactive Manual Chaos Drills"),
            p(
                "Want to see the self-healing in action with your own eyes? Open "
                "`http://127.0.0.1:9101/ui` in your browser so you can watch the 3D "
                "honeycomb react live, then run the chaos commands in Listing B-3:"
            ),
            code(
                "bash",
                "Listing B-3: Hands-on chaos commands against the running 5-node Docker cluster",
                """
# 1. Kill container 5 abruptly and verify reads continue on node 1
docker kill s3hive-node-5
curl -sf -X POST http://127.0.0.1:9101/_fly/cache/clear
curl -sf http://127.0.0.1:9101/family-cloud/hero/archive-128k.bin \\
  | shasum -a 256

# 2. Inject real disk bit-rot inside container 3 & inspect Macrophage heal
curl -sf -X POST http://127.0.0.1:9103/_fly/chaos/corrupt | jq .
curl -sf -X POST http://127.0.0.1:9101/_fly/heal | jq .
curl -sf http://127.0.0.1:9101/_fly/immune \\
  | jq '{rot: .bit_rot_neutralized, quarantined: .quarantined_nodes}'

# 3. Inspect sealed on-disk keystores inside container 1 (never plaintext!)
docker exec s3hive-node-1 head -c 48 /data/vault.phrase && echo
docker exec s3hive-node-1 ls -lh /data/catalog/catalog.redb

# 4. Restart container 5 and watch SWIM gossip restore 5/5 Alive
docker start s3hive-node-5
                """,
            ),
            h2("Drop-In Ecosystem Recipes: aws s3, restic, and rclone"),
            p(
                "Since every node speaks standard AWS S3 REST XML with SigV4 "
                "authentication, you can point your existing cloud backup tools right "
                "at the cluster in seconds. Listing B-4 uses the default local dev "
                "credentials (`s3flyadmin` / `s3flysecretkey`); swap in your own "
                "`S3_HIVE_ACCESS_KEY` and `S3_HIVE_SECRET_KEY` when deploying for "
                "real."
            ),
            code(
                "bash",
                "Listing B-4: Production-ready recipes for AWS CLI v2, restic backups, and rclone",
                """
# --- 1. Official AWS CLI v2 ---
export AWS_ACCESS_KEY_ID=s3flyadmin
export AWS_SECRET_ACCESS_KEY=s3flysecretkey
export AWS_DEFAULT_REGION=us-east-1
EP="http://127.0.0.1:9101"

aws --endpoint-url $EP s3 mb s3://studio-archive
aws --endpoint-url $EP s3 cp ./project.tar.zst s3://studio-archive/
aws --endpoint-url $EP s3 ls s3://studio-archive/ --human-readable
aws --endpoint-url $EP s3api put-bucket-versioning \\
  --bucket studio-archive --versioning-configuration Status=Enabled

# --- 2. restic Encrypted Deduplicating Backups ---
export RESTIC_REPOSITORY="s3:http://127.0.0.1:9101/restic-backups"
export RESTIC_PASSWORD="choose-a-strong-restic-passphrase"

restic init
restic backup ~/Documents ~/Pictures
restic snapshots
restic check --read-data-subset=10%

# --- 3. rclone Sync & Mount ---
# Save in ~/.config/rclone/rclone.conf:
#   [s3hive]
#   type = s3
#   provider = Other
#   access_key_id = s3flyadmin
#   secret_access_key = s3flysecretkey
#   endpoint = http://127.0.0.1:9101
#   region = us-east-1
#   force_path_style = true

rclone lsd s3hive:
rclone sync ~/Photos s3hive:studio-archive/photos --progress --transfers 8
                """,
            ),
        ],
    }


def appendix_c() -> dict:
    return {
        "part": 5,
        "part_title": "Appendices & Operational Reference",
        "part_subtitle": (
            "Complete API contracts, Docker chaos testing playbooks, security "
            "threat modeling, and bio-distributed glossary."
        ),
        "number": "C",
        "title": "Threat Model, Failure Modes & Production Tuning Cheat Sheet",
        "epigraph": (
            "Honest engineering draws a sharp line between what cryptography "
            "guarantees and what physics, weak passwords, or a hacked kernel can "
            "still break.",
            "S3-Hive Security & Operations Guide",
        ),
        "summary": (
            "Here's the practical cheat sheet for running S3-Hive safely in the "
            "real world. It lays out an honest threat model (including what's "
            "explicitly outside our scope), gives you a quick incident runbook "
            "for everyday household and studio failures, and recommends "
            "Reed-Solomon, stripe-size, and LEDBAT repair settings across small, "
            "medium, and multi-zone colonies."
        ),
        "blocks": [
            h2("Honest Engineering Threat Model"),
            p(
                "You should never trust a security design that claims to be "
                "invincible. Good engineering tells you clearly what it stops and "
                "where your own operational habits take over. Table C-1 walks through "
                "eleven real-world threats, the exact controls built into S3-Hive, "
                "and the leftover risks to keep on your radar."
            ),
            table(
                "Table C-1: S3-Hive Security Threat Model & Explicit Trust Boundaries",
                ["Threat Scenario", "S3-Hive Cryptographic / Runtime Control", "Residual Risk / Out-of-Scope Boundary"],
                [
                    [
                        "**1. Passive WAN/Internet Sniffing**",
                        "`iroh 1.6` QUIC enforces TLS 1.3 transport encryption + every object is AES-256-GCM encrypted before sharding.",
                        "Plain HTTP LAN traffic (`0.0.0.0:9000`) between browser and node is unencrypted unless fronted by Tailscale/WireGuard or a local TLS reverse proxy.",
                    ],
                    [
                        "**2. Rogue Peer Probing `/_peer/*`**",
                        "`X-Hive-Auth` BLAKE3 keyed MAC covering `(method, path, body_hash, ts)` with +/-120s replay window; unauthenticated requests get `401`.",
                        "Operators who leave the default dev `--cluster-secret` unchanged expose peer auth to anyone who knows the default string; always generate a 256-bit secret.",
                    ],
                    [
                        "**3. Byzantine Peer Serving Corrupt Shards**",
                        "Every shard read is verified against its catalog BLAKE3 digest; mismatches decay peer trust and isolate the peer into `Quarantined`.",
                        "A malicious peer can still consume bandwidth until quarantined; Immune rate limits cap request rates.",
                    ],
                    [
                        "**4. Cloud Witness Provider Snooping**",
                        "Client-side AES-256-GCM encryption + RS sharding before SigV4 upload; witness bucket sees only opaque `<hash>.shard` blobs (zero filenames or keys).",
                        "The cloud provider still observes total encrypted byte volume, request timing, and source IP metadata.",
                    ],
                    [
                        "**5. Family Member Inspecting Private Vault**",
                        "Per-owner 16-word (128-bit) Argon2id vault key encrypts both file payloads and object keys with AAD `vault-key:<owner>:<bucket>`; peers host opaque shards only.",
                        "True zero-knowledge trade-off: if the owner loses their 16-word recovery phrase and all unlocked devices fail, Private Vault files are mathematically unrecoverable.",
                    ],
                    [
                        "**6. Stolen or Compromised Laptop**",
                        "On-disk keystores sealed with `S3HIVE-SEALED-V2:` (`0600` perms); `POST /_fly/groups/{id}/revoke` adds device to revocation list and rotates `key_epoch` for forward secrecy.",
                        "Cannot retroactively erase plaintext files the laptop already downloaded before theft; full-disk OS encryption (FileVault / LUKS) remains mandatory.",
                    ],
                    [
                        "**7. Pollinator Guest Abuse**",
                        "Guest passes (`pol-...`) restrict reads/uploads to `Common` + `allowed_buckets`, block all `DELETE` (`403`), support TTL expiry, and revoke instantaneously.",
                        "An authorized guest can still copy or screenshot permitted `Common` files while their pass is active.",
                    ],
                    [
                        "**8. Ransomware Mass-Delete Burst**",
                        "`ImmuneSystem::evaluate_delete_burst` (default threshold `12` deletes/window) trips Ransomware Shield and auto-enables Bucket Versioning so deletes become recoverable `DeleteMarker`s.",
                        "Slow-drip ransomware encrypting files below the burst rate, or deleting inside a non-versioned bucket before the 12th delete, is best prevented by enabling Bucket Versioning upfront.",
                    ],
                    [
                        "**9. Offline Passcode / Passphrase Brute Force**",
                        "Memory-hard Argon2id (`v19`, 16 MiB RAM, 2 iterations, 128-bit random salt) + constant-time `subtle::ConstantTimeEq` verification.",
                        "Very weak 4-digit PINs remain vulnerable to online guessing if `/ui` is exposed directly to the public internet without a reverse-proxy lockout.",
                    ],
                    [
                        "**10. Forged or Tampered S3 API Calls**",
                        "Full `AWS4-HMAC-SHA256` signature + `x-amz-content-sha256` body verification when `--require-s3-auth` is enabled (`403` on tamper).",
                        "Defaults to `require_s3_auth=false` for local dev convenience; production & multi-user LAN nodes **must** set `S3_HIVE_REQUIRE_S3_AUTH=true`.",
                    ],
                    [
                        "**11. Compromised Local OS Root / Kernel**",
                        "`zeroize` scrubs sensitive key buffers on drop to narrow exposure windows.",
                        "**Explicitly Out of Scope**: an attacker with live root memory access on an actively running unlocked host can dump in-RAM keys.",
                    ],
                ],
            ),
            h2("Operational Failure-Mode Runbook"),
            p(
                "Real home and team storage setups fail in wonderfully messy ways: "
                "laptop lids snap shut, SSDs quietly wear out, circuit breakers trip, "
                "and siblings edit the same spreadsheet on opposite sides of an ocean. "
                "Keep Table C-2 handy as your first-response guide."
            ),
            table(
                "Table C-2: Production Failure-Mode Diagnosis & Automated Response Runbook",
                ["Failure Mode", "Telemetry Signal & Diagnosis", "Automated S3-Hive Response", "Operator Action"],
                [
                    [
                        "**Sleeping Laptops**",
                        "`GET /_fly/nodes` shows `Suspect`/`Dead` on `mac_laptop`; p99 read latency rises slightly.",
                        "Speculative hedged reads race fastest `k` alive peers; SWIM auto-revives node on wake and Macrophage catches up missed shards.",
                        "None required if `alive_nodes >= k`. Avoid placing all nodes on battery-powered laptops; include at least one always-on NAS or Cloud Witness.",
                    ],
                    [
                        "**Single-House Power / Fire Loss**",
                        "`GET /_fly/status` shows `durability.distinct_failure_domains == 1` and `quorum_warning != null`.",
                        "Honest durability engine caps reported `effective_durability_nines` at `<= 2.1` so the UI never displays misleading 11-nines claims.",
                        "Attach an offsite S3 Cloud Witness (`POST /_fly/witnesses`) or pair a family member's machine in a different city (`--zone az-remote`).",
                    ],
                    [
                        "**Local Disk > 90% Full**",
                        "`POST /_fly/nodes/telemetry` shows `disk_used_percent >= 90%` (`is_aging() == true`, `disk_mult = 0.35`).",
                        "HRW placement slashes incoming shard weight; Youth Migration begins draining shards off the full disk onto peers with `<85%` utilization.",
                        "Run `POST /_fly/gc?min_age=0` to reclaim orphan shards, configure `--storage-quota-mb`, or expand local disk.",
                    ],
                    [
                        "**SMART SSD Wear >= 75%**",
                        "`device_profile.smart_wear_percent >= 75` (`wear_mult = 0.45`, or `0.25` at `>=90%`); badge switches to `Aging · Migrate`.",
                        "28-second Youth Migration loop proactively evacuates shards onto healthy `is_youth_target()` nodes (`<=2.5yr`, weight `>=0.65`).",
                        "Trigger immediate drain via `POST /_fly/nodes/migrate-youth`, verify shard count reaches 0, then replace the dying NVMe drive.",
                    ],
                    [
                        "**Stolen Family Laptop**",
                        "Device lost/stolen; check group roster via `GET /_fly/groups`.",
                        "Once revoked, node is rejected from future group syncs and new writes encrypt under incremented `key_epoch`.",
                        "Immediately call `POST /_fly/groups/{id}/revoke` with stolen `device_id`, rotate `--cluster-secret` & `--secret-key`, and trigger remote OS wipe (Find My).",
                    ],
                    [
                        "**Ransomware Mass-Delete**",
                        "`GET /_fly/immune` shows `ransomware_shields_triggered >= 1` and alert records rogue client key.",
                        "Ransomware Shield forces `VersioningState::Enabled` on the targeted bucket, preserving objects behind `DeleteMarker`s.",
                        "Isolate infected workstation, list historical versions via `GET /{bucket}?versions`, and delete the malicious `DeleteMarker` version IDs to restore files.",
                    ],
                    [
                        "**Offline Concurrent Edits**",
                        "`GET /_fly/sync-folders` reports `last_conflicts >= 1`; sibling `<stem>.sync-conflict-<node>.<ext>` appears.",
                        "Case E5 preserves local offline edit in `.sync-conflict-*` and atomically writes canonical remote version (zero bytes lost).",
                        "Diff the canonical file against `.sync-conflict-*`, merge changes into the canonical file, and delete the conflict sibling (propagates cleanly via Case C2).",
                    ],
                    [
                        "**Silent On-Disk Bit-Rot**",
                        "`GET /_fly/immune` increments `bit_rot_neutralized`; `GET /_fly/events` logs shard hash mismatch.",
                        "Read path discards corrupt shard, reconstructs clean payload from healthy `k` peers, quarantines repeat offenders, and Macrophage overwrites shard (`?heal=1`).",
                        "Inspect host disk SMART health if bit-rot recurs on the same machine; run `POST /_fly/heal` and `POST /_fly/nodes/{id}/revive` once hardware is verified.",
                    ],
                ],
            ),
            h2("Production Tuning Cheat Sheet by Cluster Size"),
            p(
                "Picking the right Reed-Solomon `(k, m)` profile, stripe size, and "
                "LEDBAT background repair cap is a three-way balancing act between "
                "disk efficiency `(k+m)/k`, how many simultaneous machine failures you "
                "can shrug off (`m`), and Mean Time To Repair (MTTR) when a drive "
                "dies. Table C-3 summarizes proven defaults for three common setups."
            ),
            table(
                "Table C-3: Recommended Erasure Profile, Stripe Size & LEDBAT Repair Budget by Cluster Size",
                [
                    "Cluster Tier",
                    "Erasure Profile `RS(k,m)`",
                    "Storage Overhead",
                    "Max Dead Nodes (`m`)",
                    "`--stripe-size-kb`",
                    "`--repair-budget-mbps`",
                    "Failure-Domain & Witness Strategy",
                ],
                [
                    [
                        "**Small Starter**\n(2 to 3 Devices)",
                        "`RS(2,1)` (3 nodes) or `RS(2,2)` (3 nodes + Witness)",
                        "`1.50x` (`2,1`) or `2.00x` (`2,2`)",
                        "`1` or `2`",
                        "`4096` (4 MiB)",
                        "`8 to 12` MiB/s",
                        "Attach **1 Encrypted S3 Cloud Witness** (Backblaze B2 / Cloudflare R2) so a 3-device apartment gains a 2nd independent failure domain & survives a laptop sleep + drive failure.",
                    ],
                    [
                        "**Family / Studio**\n(5 to 6 Devices)",
                        "`RS(3,2)` (5 nodes) or `RS(4,2)` (6 nodes)",
                        "`1.67x` (`3,2`) or `1.50x` (`4,2`)",
                        "`2` simultaneous",
                        "`4096` (or `1024 to 2048` for heavy 4K scrubbing)",
                        "`16` MiB/s (default)",
                        "Spread across >=2 physical sites + 1 Cloud Witness (`az-1..az-5`). Matches the verified `docker-compose.yml` topology; phones stay `ClientOnly`.",
                    ],
                    [
                        "**Multi-Zone Colony**\n(10+ Devices)",
                        "`RS(6,4)` (>11 nines) or `RS(6,3)` (9+ nodes)",
                        "`1.67x` (`6,4`) or `1.50x` (`6,3`)",
                        "`4` (`6,4`) or `3` (`6,3`)",
                        "`4096 to 8192` (4 to 8 MiB)",
                        "`24 to 48` MiB/s (GbE LAN) / `12 to 16` MiB/s (WAN)",
                        "Distribute across >=4 distinct zones (homes, studio NAS, offsite cloud witnesses) so an entire city outage removes at most 1 to 2 shards out of 10.",
                    ],
                ],
            ),
            note(
                "Tuning LEDBAT Repair Budget vs. MTTR & Correlated Domains",
                "Turning up `--repair-budget-mbps` shortens Mean Time To Repair (MTTR) "
                "after a drive dies, which directly raises annual durability. Still, "
                "leaving repairs uncapped on a home internet connection can make Zoom "
                "calls stutter during a multi-terabyte Youth Migration. On 1 Gbps LAN "
                "clusters, `24 to 48 MiB/s` heals fast with plenty of headroom to "
                "spare; over asymmetric home cable internet, keep repairs at "
                "`8 to 16 MiB/s`. Above all, don't forget the golden rule from Part I: "
                "**ten disks under one roof share one power strip and one fire alarm**. "
                "Adding even a $0.006/GB offsite Cloud Witness does far more for real "
                "disaster survival than stacking three extra parity drives in the same "
                "closet.",
            ),
        ],
    }


def appendix_d() -> dict:
    return {
        "part": 5,
        "part_title": "Appendices & Operational Reference",
        "part_subtitle": (
            "Complete API contracts, Docker chaos testing playbooks, security "
            "threat modeling, and bio-distributed glossary."
        ),
        "number": "D",
        "title": "Glossary of Bio-Distributed Storage Terms",
        "epigraph": (
            "Clear words make distributed protocols much easier to reason about "
            "and debug.",
            "S3-Hive Technical Lexicon",
        ),
        "summary": (
            "A plain-English, alphabetical quick reference covering all 44 "
            "cryptography, erasure-coding, bio-inspired networking, and GPU UI "
            "terms used throughout S3-Hive and this book."
        ),
        "blocks": [
            h2("A to G"),
            bullets([
                "**AAD (Additional Authenticated Data)**: Plaintext context labels mixed straight into an AES-256-GCM authentication tag so an attacker can't copy encrypted bytes from one bucket, key, version, or stripe into another (for example, `bucket/key/version/stripe_index`, `vault-key:<owner>:<bucket>`, or `s3hive-keystore:<label>`).",
                "**AES-256-GCM**: Authenticated Encryption with Associated Data (AEAD) cipher used across S3-Hive for SSE-S3 object encryption, Private Vault filenames and payloads, and sealed on-disk keystores, always pairing each stripe with a fresh OS-random 96-bit nonce.",
                "**Argon2id**: Memory-hard key derivation function (`v19`, 16 MiB RAM, 2 iterations, 1 lane in `s3-fly-core::crypto`) that slows down GPU and ASIC brute-force cracking when stretching 16-word Vault recovery phrases, Swarm Group passphrases, and LAN Web UI passcodes.",
                "**Atomic Swap (`write -> sync_all -> rename`)**: Crash-safe file replacement pattern used by `DiskShardStore`, `FolderSyncManager`, and `folder_sync.json` so a sudden power cut or concurrent reader never sees a half-written file.",
                "**Bathtub Wear Curve (`age_factor`)**: Hardware reliability curve in `DeviceProfile` that scores newer gear (`<=1.5 yr`) at `1.00` while dropping aging hardware (`>=4 yr`) and worn SSDs steeply down toward `0.15`.",
                "**BEP-14 LPD (Local Peer Discovery)**: BitTorrent-style UDP multicast beacon listener (background loop #5) that lets Swarm Group devices on the same Wi-Fi or LAN spot each other and sync automatically without typing IP addresses.",
                "**Bit-Rot**: Silent corruption of bits sitting on spinning drives or flash memory without any OS error; caught on every shard read and Macrophage scrub by checking 256-bit BLAKE3 hashes.",
                "**BLAKE3 Merkle Root (`blake3_root`)**: Deterministic binary Merkle tree digest over an object's ordered shard hashes, returned in `x-fly-blake3-root` and used for both integrity checks and 3-way folder sync.",
                "**Byzantine Quarantine (`NodeState::Quarantined`)**: Immune lockout state triggered when a peer keeps serving corrupt or forged shards; quarantined hosts get pulled out of HRW placement and hedged reads and appear under a violet containment halo in the 3D Hive.",
                "**ClientOnly Role (`storage_eligible = false`)**: Default hardware policy for phones (`DeviceClass::Phone`) so iPhones and Android devices browse, upload, and preview files freely without hosting heavy Reed-Solomon shards that would chew up battery and flash storage.",
                "**Cloud Witness (`S3WitnessConfig`)**: A zero-knowledge offsite S3-compatible bucket (AWS S3, Backblaze B2, Cloudflare R2, MinIO, or another S3-Hive node) holding opaque encrypted `<hash>.shard` blobs over AWS SigV4 so your durability survives a single-house disaster.",
                "**Common Lane (`StorageVisibility::Common`)**: Default shared privacy lane replicated across Swarm Group devices and optionally shared (read and upload, never delete) with invited Pollinator guests.",
                "**DeleteMarker**: Non-destructive tombstone added by `DELETE` on a versioned bucket (and turned on automatically by the Ransomware Shield), hiding a file from normal listings while keeping all older versions ready to restore.",
                "**Epoch Rotation (`key_epoch`)**: Forward-secret group key upgrade triggered by `POST /_fly/groups/{id}/revoke`; revoked laptops can't decrypt new files encrypted under the newer epoch, while honest devices keep historical epoch keys so older files remain readable.",
                "**Folder Sync Ledger (`folder_sync.json`)**: Persistent per-rule map of `SyncedFileRecord { local_blake3, remote_blake3_root, remote_version_id, size, synced_at }` that acts as the third comparison point (the \"Polaroid\") in `FolderSyncManager`'s 3-way reconciliation.",
                "**Galois Field `GF(2^8)`**: Finite 256-value math field where `reed-solomon-erasure` performs exact byte-level matrix math to split `k` data shards into `k+m` total shards and rebuild any `m` missing or damaged shards with zero rounding error.",
                "**GPUI (`gpui 0.2.2`)**: Zed Industries' GPU-accelerated Rust UI framework that renders `s3-fly-desktop` straight onto Apple Metal with zero Electron or Chromium overhead.",
            ]),
            h2("H to P"),
            bullets([
                "**Hedged Read**: Speculative read strategy that asks `k + hedged_read_fanout` peers for shards in parallel and cancels slow stragglers the instant `k` verified shards arrive, cutting p99 tail latency caused by sleeping laptops or busy disks.",
                "**HLC (Hybrid Logical Clock)**: Monotonic timestamp blending real wall-clock time with a logical counter so CRDT catalog merges during SWIM gossip settle conflicts deterministically even when two host clocks drift slightly apart.",
                "**iroh QUIC v2 (`s3-hive/p2p/2`)**: NAT-traversing internet P2P transport powered by `iroh 1.6` (TLS 1.3 QUIC, UDP hole-punching, N0 DERP relays, and sealed Ed25519 identity in `iroh.key`) carrying binary `postcard` frames prefixed with 4-byte magic `SH\\x02\\x00`.",
                "**LEDBAT Repair Budget (`--repair-budget-mbps`)**: Bandwidth ceiling inspired by Low-Extra-Delay Background Transport (default `16 MiB/s`) that paces Macrophage healing and Youth Migration so background transfers never choke interactive uploads or home Wi-Fi.",
                "**LocalOnly Lane (`StorageVisibility::LocalOnly`)**: Strict device-only privacy lane saved solely inside the local host's `DiskShardStore`, never gossiped to peers and never visible to Pollinator guests.",
                "**Macrophage Scrubber**: Autonomous self-healing worker (background loop #2, cadence tuned by the AI Cortex) that verifies shard availability and BLAKE3 digests across the swarm, rebuilds missing or bit-rotted shards via Reed-Solomon, and writes repaired replacements (`?heal=1`).",
                "**MetadataTorrent**: Compact BitTorrent-inspired signed manifest (`metadata_info_hash`, `revision`, piece inventory) shared among Swarm Group devices during handshakes and PEX rounds.",
                "**Multipart Upload**: Standard S3 upload protocol (`?uploads`, `?partNumber=&uploadId=`, `CompleteMultipartUpload`) that lets tools like `aws s3` and `rclone` stream giant files in parallel chunks before sealing them atomically into striped Reed-Solomon objects.",
                "**Organism Genome (`OrganismGenome`)**: Live tunable vector of runtime knobs (`hedged_read_fanout`, `hot_cache_mb`, `mitosis_access_threshold`, `scrub_interval_secs`, `rate_limit_rps`, `recommended_profile`) evolved online by the AI Cortex.",
                "**Painter's Algorithm**: Back-to-front depth-sorting method used in `hive_canvas.rs` (`sort_by y_floor`) to paint solid-looking 3D extruded hexagonal columns and flying bees onto GPUI's 2D vector Metal canvas with accurate overlap.",
                "**Pheromone Routing**: Bio-inspired peer preference score blending live latency, uptime, and transfer success so quick, reliable nodes naturally draw read traffic while sluggish or struggling peers cool off.",
                "**Pollinator Pass (`pol-...`)**: Scoped, time-limited, revocable guest token (`X-S3Fly-Pass` / `?pass=`) giving a friend or collaborator browser or S3 access strictly to allowed `Common` buckets with clear attribution (`Name (Pollinator)`) and zero delete or Private Vault access.",
                "**PrivateVault Lane (`StorageVisibility::PrivateVault`)**: Zero-knowledge personal privacy lane encrypted under the owner's 16-word (128-bit) Argon2id key before sharding; other devices reliably hold your opaque RS shards for durability without ever seeing a filename or byte of plaintext.",
                "**Project Phoenix Pattern**: Pure-Rust desktop architecture (popularized by Discord's native core strategy) that embeds the async storage core (`DesktopCore`) right inside a GPU-rendered native app (`gpui`) connected by non-blocking channels instead of Electron and IPC.",
            ]),
            h2("Q to Z"),
            bullets([
                "**Ransomware Shield**: Behavioral guard inside `s3-fly-immune` that watches per-client delete velocity (`ransomware_delete_threshold`, default `12`) and automatically flips Bucket Versioning on so mass deletes turn into recoverable `DeleteMarker`s.",
                "**`redb` (`redb 2.4`)**: Pure-Rust, zero-copy, ACID-transactional embedded B-tree database storing S3-Hive's object and bucket metadata at `<data_dir>/catalog/catalog.redb`, avoiding `catalog.json` rewrite corruption.",
                "**Reed-Solomon `RS(k, m)`**: Systematic erasure code that splits each encrypted stripe into `k` data shards and `m` parity shards so any `k` of the `k + m` shards rebuild the original stripe byte-for-byte, surviving up to `m` simultaneous host failures at `(k+m)/k` storage overhead.",
                "**`S3HIVE-SEALED-V2:`**: On-disk AES-256-GCM envelope format (`0600` POSIX permissions) that seals sensitive local secrets (`vault.phrase`, `iroh.key`, `witnesses.json`) so plaintext keys never sit exposed inside `<data_dir>`.",
                "**SigV4 (`AWS4-HMAC-SHA256`)**: Amazon Web Services Signature Version 4 authentication scheme implemented in `s3-fly-core::crypto` for both `Authorization` headers (with `x-amz-content-sha256` body checks) and expiring presigned URLs.",
                "**SMART Wear (`smart_wear_percent`)**: NVMe/SSD flash wear metric (`0 to 100%`) reported through `POST /_fly/nodes/{id}/smart-wear`; hitting `>=75%` marks the drive aging and kicks off Youth Migration before the SSD dies.",
                "**Stripe-Selective Seek (`x-hive-stripes-decoded`)**: S3-Hive's streaming erasure layout splitting large files into independent 4 MiB encrypted RS stripes so HTTP `206` byte-range requests decode only the stripes overlapping `[start, end]` in O(1) time and memory.",
                "**SWIM Gossip**: Scalable Weakly-consistent Infection-style Process Group Membership protocol (background loop #1, 2-second cadence) that spreads peer liveness (`Alive`, `Suspect`, `Dead`), hardware profiles, and digest-filtered HLC catalog deltas with no central master.",
                "**Three-Way Reconciliation**: Conflict-free folder sync comparing `(Local Now, Remote Now, Last Known Ledger)` by BLAKE3 hashes so clean deletes propagate, edits beat deletes, and true concurrent offline edits preserve both versions via `<stem>.sync-conflict-<node>.<ext>`.",
                "**UCB1 Bandit (Upper Confidence Bound)**: Online multi-armed bandit inside `s3-fly-cortex` that balances sticking with winning genome tweaks against trying under-tested arms (`MutationArm::ALL`) using live latency, hit-rate, and durability scores, rolling back automatically if performance slips.",
                "**Viral Mitosis**: Popularity-driven caching and replication rule that copies hot objects crossing `mitosis_access_threshold` reads onto extra edge peers to soak up traffic spikes and lower read latency.",
                "**Weighted HRW (Highest Random Weight / Rendezvous Hashing)**: Deterministic, masterless placement formula scoring candidate peers by `-weight / ln(u)` (where `weight` blends `DeviceProfile::health_weight()`, pheromone score, and zone spread) so shards naturally prefer fresh, reliable hardware across distinct failure domains with minimal reshuffling when nodes join or leave.",
                "**Youth Migration**: Autonomous background loop (`migrate_from_aging_devices`, every 28 seconds) that spots hardware crossing age (`>=4 yr`), NVMe SMART wear (`>=75%`), disk fullness (`>=90%`), or low health weight (`<0.60`) thresholds and streams its Reed-Solomon shards onto younger, healthier `is_youth_target()` machines before a drive fails.",
            ]),
        ],
    }


def get_chapters() -> list[dict]:
    return [
        chapter_13(),
        chapter_14(),
        chapter_15(),
        appendix_a(),
        appendix_b(),
        appendix_c(),
        appendix_d(),
    ]
