(() => {
  'use strict';

  const SHARD_LABELS = [
    { id: 'D0', kind: 'Data', group: 'L0' },
    { id: 'D1', kind: 'Data', group: 'L0' },
    { id: 'D2', kind: 'Data', group: 'L0' },
    { id: 'D3', kind: 'Data', group: 'L1' },
    { id: 'D4', kind: 'Data', group: 'L1' },
    { id: 'D5', kind: 'Data', group: 'L1' },
    { id: 'P0', kind: 'Global Parity', group: 'G' },
    { id: 'P1', kind: 'Global Parity', group: 'G' },
    { id: 'L0', kind: 'Local Parity', group: 'L0' },
    { id: 'L1', kind: 'Local Parity', group: 'L1' },
  ];

  const INITIAL_NODES = () => ([
    { id: 'node-0', name: 'MacBook Pro M4', role: 'macOS · GPUI', transport: 'LAN 1.2 Gbps', status: 'online', shards: 18 },
    { id: 'node-1', name: 'Synology DS923+', role: 'Linux NAS · 4x8TB', transport: 'LAN 2.5 Gbps', status: 'online', shards: 24 },
    { id: 'node-2', name: 'Ubuntu Mini-PC', role: 'Linux · systemd', transport: 'LAN 1.0 Gbps', status: 'online', shards: 19 },
    { id: 'node-3', name: 'Workstation PC', role: 'Windows 11 · DX11', transport: 'LAN 1.0 Gbps', status: 'online', shards: 17 },
    { id: 'node-4', name: 'iPhone 16 Pro', role: 'iOS SwiftUI', transport: 'iroh QUIC · 5G', status: 'online', shards: 11 },
    { id: 'node-5', name: 'Pixel 9 Pro', role: 'Android Compose', transport: 'iroh QUIC · Wi-Fi', status: 'online', shards: 11 },
    { id: 'node-6', name: 'Studio Mac Mini', role: 'macOS · Always-On', transport: 'LAN 2.5 Gbps', status: 'online', shards: 22 },
    { id: 'node-7', name: 'Garage Pi 5', role: 'ARM64 · USB SSD', transport: 'LAN 1.0 Gbps', status: 'online', shards: 16 },
    { id: 'node-8', name: 'Parent House NAS', role: 'Off-Site Peer', transport: 'iroh QUIC · WAN', status: 'online', shards: 20 },
    { id: 'node-9', name: 'Cloudflare R2', role: 'S3Witness (Encrypted)', transport: 'HTTPS · Witness', status: 'online', shards: 20 },
  ]);

  const INITIAL_OBJECTS = () => ([
    {
      id: 'obj-1',
      bucket: 'family-photos',
      lane: 'shared',
      key: 'family-trip-4k.mov',
      size: 428_510_208,
      ext: 'VID',
      badge: 'vid',
      hash: 'b3:9a4f7c12d80e6b31f44e8c92a01b77d2',
      etag: '"9a4f7c12d80e6b31f44e8c92"',
      modified: '2026-12-22T18:40:12Z',
      encrypted: false,
    },
    {
      id: 'obj-2',
      bucket: 'family-photos',
      lane: 'shared',
      key: 'kyoto-autumn-raw.dng',
      size: 46_920_192,
      ext: 'IMG',
      badge: 'img',
      hash: 'b3:4e821ac907fd2b66c3189e0411a5fe20',
      etag: '"4e821ac907fd2b66c3189e04"',
      modified: '2026-12-21T09:15:44Z',
      encrypted: false,
    },
    {
      id: 'obj-3',
      bucket: 'family-photos',
      lane: 'shared',
      key: 'architecture-notes.pdf',
      size: 10_852_761,
      ext: 'PDF',
      badge: 'doc',
      hash: 'b3:7c30d9e41a665f08b92e147ca08d3319',
      etag: '"7c30d9e41a665f08b92e147c"',
      modified: '2026-12-20T14:22:08Z',
      encrypted: false,
    },
    {
      id: 'obj-4',
      bucket: 'homelab-backups',
      lane: 'shared',
      key: 'restic/snapshots/2026-12-23.pack',
      size: 184_320_512,
      ext: 'PACK',
      badge: 'arc',
      hash: 'b3:1d99a04e71c3f8b2660412ea5c977b10',
      etag: '"1d99a04e71c3f8b2660412ea"',
      modified: '2026-12-23T03:00:04Z',
      encrypted: false,
    },
    {
      id: 'obj-5',
      bucket: 'homelab-backups',
      lane: 'shared',
      key: 'postgres-homelab-dump.zst',
      size: 62_418_944,
      ext: 'ZST',
      badge: 'arc',
      hash: 'b3:6f2b881c9a05d11e73f0a42b8e5509cc',
      etag: '"6f2b881c9a05d11e73f0a42b"',
      modified: '2026-12-23T04:10:00Z',
      encrypted: false,
    },
    {
      id: 'obj-6',
      bucket: 'family-photos',
      lane: 'vault',
      key: 'tax-returns-2026.pdf',
      size: 3_914_240,
      ext: 'PDF',
      badge: 'doc',
      hash: 'b3:c81e50b42f199d7a3e6088c14ab7f092',
      etag: '"c81e50b42f199d7a3e6088c1"',
      modified: '2026-12-19T20:11:30Z',
      encrypted: true,
    },
    {
      id: 'obj-7',
      bucket: 'family-photos',
      lane: 'vault',
      key: 'passport-scans-encrypted.zip',
      size: 14_280_704,
      ext: 'ZIP',
      badge: 'arc',
      hash: 'b3:f10a772e90b4c1882a6d55e193cf4018',
      etag: '"f10a772e90b4c1882a6d55e1"',
      modified: '2026-12-15T11:04:50Z',
      encrypted: true,
    },
    {
      id: 'obj-8',
      bucket: 'family-photos',
      lane: 'local',
      key: 'scratch-render-cache.log',
      size: 8_421_376,
      ext: 'LOG',
      badge: 'txt',
      hash: 'b3:2b7d1409ca58e331f0a69d4c7712e8ab',
      etag: '"2b7d1409ca58e331f0a69d4c"',
      modified: '2026-12-23T05:45:00Z',
      encrypted: false,
    },
  ]);

  const TOUR_STEPS = [
    {
      title: 'Upload & Stripe with RS(6,4)+LRC',
      desc: 'Drop any local file (stays 100% in browser RAM) or click Sample Upload to watch 10 erasure shards fan out across devices.',
      cta: 'Upload Sample Clip',
      view: 'drive',
    },
    {
      title: 'Unlock the Zero-Knowledge Private Vault',
      desc: 'Switch to the Private Vault lane and unlock with the demo 16-word Argon2id seed — peers only store blind AES-256-GCM ciphertext.',
      cta: 'Open Private Vault',
      view: 'drive',
    },
    {
      title: 'Kill 3 Devices & Prove Zero Data Loss',
      desc: 'Open Swarm 3D and take 3 hosts offline. Any 6 of 10 shards still reconstruct 100% of your file with zero cloud rent.',
      cta: 'Kill 3 Devices',
      view: 'swarm',
    },
    {
      title: 'Run Macrophage LRC Self-Healing',
      desc: 'Rebuild missing shards using Azure-style Local Reconstruction Codes (-93.3% repair bandwidth vs naive RS(6,4)).',
      cta: 'Heal Missing Shards',
      view: 'swarm',
    },
    {
      title: 'Trip the Ransomware Delete-Storm Shield',
      desc: 'Simulate a rogue client firing 25 rapid DELETE calls — watch Immune quarantine the peer and preserve immutable WORM snapshots.',
      cta: 'Run Ransomware Drill',
      view: 'immune',
    },
  ];

  const state = {
    view: 'drive',
    bucket: 'family-photos',
    lane: 'shared',
    search: '',
    vaultUnlocked: false,
    nodes: INITIAL_NODES(),
    objects: INITIAL_OBJECTS(),
    selectedId: 'obj-1',
    cliTool: 'aws',
    tourStep: 0,
    tourCompleted: new Set(),
    tourHidden: false,
    immuneTripped: false,
    events: [],
    wormSnapshots: [
      { id: 'worm-20261223-0500', label: 'Daily Auto Snapshot', objects: 8, hlc: '1798002000.004', lockedUntil: '2027-01-22' },
      { id: 'worm-20261222-0500', label: 'Pre-Sync Checkpoint', objects: 7, hlc: '1797915600.001', lockedUntil: '2027-01-21' },
    ],
    bees: [],
    dark: window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches,
    toastTimer: null,
  };

  const $ = (sel) => document.querySelector(sel);
  const $$ = (sel) => Array.from(document.querySelectorAll(sel));

  function nowTime() {
    const d = new Date();
    return d.toTimeString().slice(0, 8);
  }

  function addEvent(level, msg) {
    state.events.unshift({ time: nowTime(), level, msg });
    if (state.events.length > 30) state.events.pop();
  }

  function formatBytes(bytes) {
    if (bytes < 1024) return `${bytes} B`;
    const units = ['KB', 'MB', 'GB', 'TB'];
    let v = bytes / 1024;
    let i = 0;
    while (v >= 1024 && i < units.length - 1) {
      v /= 1024;
      i++;
    }
    return `${v.toFixed(v >= 100 ? 0 : 1)} ${units[i]}`;
  }

  function extBadge(filename) {
    const ext = (filename.split('.').pop() || 'BIN').toUpperCase().slice(0, 4);
    if (['PNG', 'JPG', 'JPEG', 'WEBP', 'DNG', 'HEIC', 'SVG'].includes(ext)) return { ext, cls: 'img' };
    if (['MOV', 'MP4', 'MKV', 'WEBM'].includes(ext)) return { ext, cls: 'vid' };
    if (['PDF', 'DOC', 'DOCX', 'MD'].includes(ext)) return { ext, cls: 'doc' };
    if (['ZIP', 'ZST', 'TAR', 'GZ', 'PACK'].includes(ext)) return { ext, cls: 'arc' };
    return { ext, cls: 'txt' };
  }

  function showToast(msg, tone = 'info') {
    const el = $('#toast');
    const dotClass = tone === 'error' ? 'dot-red' : tone === 'warn' ? 'dot-gold' : tone === 'violet' ? 'dot-violet' : 'dot-green';
    el.innerHTML = `<span class="dot ${dotClass}"></span><span>${escapeHtml(msg)}</span>`;
    el.classList.add('show');
    clearTimeout(state.toastTimer);
    state.toastTimer = setTimeout(() => el.classList.remove('show'), 3600);
  }

  function escapeHtml(str) {
    return String(str)
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;');
  }

  function onlineNodesCount() {
    return state.nodes.filter((n) => n.status === 'online').length;
  }

  function visibleObjects() {
    const q = state.search.trim().toLowerCase();
    return state.objects.filter((o) => {
      if (o.bucket !== state.bucket) return false;
      if (o.lane !== state.lane) return false;
      if (q && !o.key.toLowerCase().includes(q) && !o.hash.toLowerCase().includes(q)) return false;
      return true;
    });
  }

  function getSelectedObject() {
    const found = state.objects.find((o) => o.id === state.selectedId);
    if (found) return found;
    return state.objects[0] || null;
  }

  function setTheme(dark) {
    state.dark = dark;
    document.body.classList.toggle('theme-dark', dark);
    $('#theme-icon').innerHTML = dark
      ? '<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41"/>'
      : '<path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z"/>';
  }

  function switchView(view) {
    state.view = view;
    $$('.view-panel').forEach((p) => p.classList.toggle('active', p.id === `view-${view}`));
    $$('.nav-btn').forEach((b) => {
      const active = b.dataset.view === view;
      b.classList.toggle('active', active);
      b.setAttribute('aria-selected', String(active));
    });
    $$('.mobile-nav-btn').forEach((b) => b.classList.toggle('active', b.dataset.view === view));
    if (view === 'swarm') {
      resizeHiveCanvas();
      drawHive(performance.now());
    }
    if (view === 'cli') {
      renderCli();
    }
  }

  function markTourDone(stepIdx) {
    state.tourCompleted.add(stepIdx);
    if (state.tourStep === stepIdx && stepIdx < TOUR_STEPS.length - 1) {
      state.tourStep = stepIdx + 1;
    }
    renderTour();
  }

  function renderTour() {
    const bar = $('#tour-bar');
    const reopen = $('#tour-reopen-btn');
    bar.classList.toggle('is-hidden', state.tourHidden);
    reopen.style.display = state.tourHidden ? 'inline-flex' : 'none';

    const step = TOUR_STEPS[state.tourStep];
    $('#tour-step-badge').textContent = `STEP ${state.tourStep + 1} / ${TOUR_STEPS.length}`;
    $('#tour-title').textContent = step.title;
    $('#tour-desc').textContent = step.desc;
    $('#tour-action-btn').textContent = step.cta;
    $('#tour-next-btn').textContent = state.tourStep === TOUR_STEPS.length - 1 ? 'Restart' : 'Next';

    const dots = $('#tour-dots');
    dots.innerHTML = TOUR_STEPS.map((_, idx) => {
      const cls = idx === state.tourStep ? 'active' : state.tourCompleted.has(idx) ? 'done' : '';
      return `<span class="tour-dot ${cls}"></span>`;
    }).join('');
  }

  function renderRail() {
    const buckets = ['family-photos', 'homelab-backups'];
    $('#bucket-list').innerHTML = buckets.map((b) => {
      const count = state.objects.filter((o) => o.bucket === b).length;
      const active = state.bucket === b;
      return `
        <button class="rail-item ${active ? 'active' : ''}" type="button" data-bucket="${b}">
          <span class="rail-item-left">
            <span class="dot ${b === 'family-photos' ? 'dot-blue' : 'dot-gold'}"></span>
            <span class="rail-name">${b}</span>
          </span>
          <span class="rail-count tnum">${count}</span>
        </button>`;
    }).join('');

    $$('#bucket-list .rail-item').forEach((btn) => {
      btn.addEventListener('click', () => {
        state.bucket = btn.dataset.bucket;
        const list = visibleObjects();
        if (list.length) state.selectedId = list[0].id;
        renderAll();
      });
    });

    const online = onlineNodesCount();
    const badge = $('#rail-quorum-badge');
    const fill = $('#rail-quorum-fill');
    badge.textContent = `${online} / 10 online`;
    badge.className = `chip tnum ${online >= 8 ? 'chip-green' : online >= 6 ? 'chip-gold' : 'chip-red'}`;
    fill.style.width = `${(online / 10) * 100}%`;
    fill.style.background = online >= 8 ? 'var(--emerald)' : online >= 6 ? 'var(--honey)' : 'var(--rose)';

    const wormEl = $('#rail-worm-status');
    wormEl.textContent = state.immuneTripped ? 'SHIELD TRIPPED' : 'ARMED';
    wormEl.style.color = state.immuneTripped ? 'var(--rose)' : 'var(--emerald)';
  }

  function renderDrive() {
    const sharedCount = state.objects.filter((o) => o.bucket === state.bucket && o.lane === 'shared').length;
    const vaultCount = state.objects.filter((o) => o.bucket === state.bucket && o.lane === 'vault').length;
    const localCount = state.objects.filter((o) => o.bucket === state.bucket && o.lane === 'local').length;

    $('#lane-count-shared').textContent = `${sharedCount} file${sharedCount === 1 ? '' : 's'}`;
    $('#lane-count-vault').textContent = state.vaultUnlocked
      ? `${vaultCount} unlocked`
      : `${vaultCount} locked`;
    $('#lane-count-local').textContent = `${localCount} file${localCount === 1 ? '' : 's'}`;

    $$('.lane-card').forEach((card) => {
      const active = card.dataset.lane === state.lane;
      card.classList.toggle('active', active);
      card.setAttribute('aria-pressed', String(active));
    });

    const showVaultGate = state.lane === 'vault' && !state.vaultUnlocked;
    $('#vault-gate').classList.toggle('active', showVaultGate);
    $('#lock-vault-btn').style.display = state.lane === 'vault' && state.vaultUnlocked ? 'inline-flex' : 'none';

    $('#active-bucket-title').textContent = `s3://${state.bucket}`;
    const laneNames = { shared: 'Shared Space · RS(6,4)+LRC', vault: 'Private Vault · Argon2id + AES-256-GCM', local: 'Local Only · FastCDC' };
    $('#active-lane-chip').textContent = laneNames[state.lane];

    const rows = visibleObjects();
    $('#object-count-chip').textContent = `${rows.length} object${rows.length === 1 ? '' : 's'}`;

    const rowsEl = $('#file-rows');
    if (showVaultGate) {
      rowsEl.innerHTML = `<div style="padding:26px 16px;text-align:center;color:var(--ink-2)">Private Vault is sealed. Click <strong>Unlock Private Vault</strong> above to decrypt client-side keys in browser memory.</div>`;
    } else if (!rows.length) {
      rowsEl.innerHTML = `<div style="padding:26px 16px;text-align:center;color:var(--ink-2)">No objects match this bucket/filter yet. Drop a file above or click <strong>+ Upload Sample 4K Clip</strong>.</div>`;
    } else {
      if (!rows.some((r) => r.id === state.selectedId)) {
        state.selectedId = rows[0].id;
      }
      const online = onlineNodesCount();
      rowsEl.innerHTML = rows.map((o) => {
        const selected = o.id === state.selectedId;
        const protChip = o.lane === 'local'
          ? '<span class="chip chip-gold">Local Only</span>'
          : o.encrypted
            ? `<span class="chip chip-violet tnum">AES-256 · ${online}/10</span>`
            : `<span class="chip ${online >= 6 ? 'chip-green' : 'chip-red'} tnum">RS(6,4) · ${online}/10</span>`;
        return `
          <div class="file-row ${selected ? 'selected' : ''}" role="listitem" tabindex="0" data-id="${o.id}">
            <div class="file-main">
              <div class="file-badge ${o.badge}">${escapeHtml(o.ext)}</div>
              <div class="file-text">
                <div class="file-name">${escapeHtml(o.key)}</div>
                <div class="file-meta">${escapeHtml(o.hash.slice(0, 26))}…</div>
              </div>
            </div>
            <div class="col-lane">${protChip}</div>
            <div class="mono tnum" style="font-size:12px;color:var(--ink-2)">${formatBytes(o.size)}</div>
            <div class="row-actions">
              <button class="btn-icon" type="button" data-action="verify" data-id="${o.id}" title="Verify BLAKE3 &amp; Quorum" aria-label="Verify ${escapeHtml(o.key)}">
                <svg class="ico" viewBox="0 0 24 24"><path d="M20 6L9 17l-5-5"/></svg>
              </button>
              <button class="btn-icon" type="button" data-action="cli" data-id="${o.id}" title="Open in S3 CLI" aria-label="S3 CLI for ${escapeHtml(o.key)}">
                <svg class="ico" viewBox="0 0 24 24"><polyline points="4 17 10 11 4 5"/><line x1="12" y1="19" x2="20" y2="19"/></svg>
              </button>
              <button class="btn-icon btn-icon-danger" type="button" data-action="delete" data-id="${o.id}" title="Delete object" aria-label="Delete ${escapeHtml(o.key)}">
                <svg class="ico" viewBox="0 0 24 24"><polyline points="3 6 5 6 21 6"/><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/></svg>
              </button>
            </div>
          </div>`;
      }).join('');

      $$('#file-rows .file-row').forEach((row) => {
        row.addEventListener('click', (e) => {
          const btn = e.target.closest('button[data-action]');
          if (btn) {
            e.stopPropagation();
            handleRowAction(btn.dataset.action, btn.dataset.id);
            return;
          }
          state.selectedId = row.dataset.id;
          renderDrive();
        });
        row.addEventListener('keydown', (e) => {
          if (e.key === 'Enter' || e.key === ' ') {
            e.preventDefault();
            state.selectedId = row.dataset.id;
            renderDrive();
          }
        });
      });
    }

    renderShardInspector();
  }

  function renderShardInspector() {
    const obj = getSelectedObject();
    const online = onlineNodesCount();
    const readable = obj && obj.lane === 'local' ? true : online >= 6;

    $('#inspector-obj-name').textContent = obj ? obj.key : 'none';
    const healthChip = $('#inspector-health-chip');
    if (obj && obj.lane === 'local') {
      healthChip.textContent = 'Pinned locally · No network replication';
      healthChip.className = 'chip chip-gold';
    } else if (online === 10) {
      healthChip.textContent = '10/10 intact · Readable';
      healthChip.className = 'chip chip-green tnum';
    } else if (readable) {
      healthChip.textContent = `${online}/10 intact · Readable (${10 - online} degraded)`;
      healthChip.className = 'chip chip-gold tnum';
    } else {
      healthChip.textContent = `${online}/10 online · Quorum Lost (<6)`;
      healthChip.className = 'chip chip-red tnum';
    }

    const grid = $('#shard-grid');
    grid.innerHTML = SHARD_LABELS.map((sh, idx) => {
      const node = state.nodes[idx];
      const cls = node.status === 'offline'
        ? 'is-offline'
        : node.status === 'bitrot'
          ? 'is-bitrot'
          : node.status === 'quarantined'
            ? 'is-quarantined'
            : '';
      const statusText = node.status === 'online'
        ? 'BLAKE3 OK'
        : node.status === 'offline'
          ? 'OFFLINE'
          : node.status === 'bitrot'
            ? 'HASH MISMATCH'
            : 'QUARANTINED';
      return `
        <button class="shard-cell ${cls}" type="button" data-node-idx="${idx}" title="Click to toggle ${escapeHtml(node.name)} online/offline">
          <div class="shard-head">
            <span class="shard-id">${sh.id}</span>
            <span class="shard-kind">${sh.kind}</span>
          </div>
          <div class="shard-host">${escapeHtml(node.name)}</div>
          <div class="shard-status">${statusText}</div>
        </button>`;
    }).join('');

    $$('#shard-grid .shard-cell').forEach((cell) => {
      cell.addEventListener('click', () => {
        toggleNode(Number(cell.dataset.nodeIdx));
      });
    });
  }

  function renderSwarm() {
    const online = onlineNodesCount();
    const offline = 10 - online;
    const faultBudget = Math.max(0, online - 6);
    $('#kpi-online').textContent = `${online} / 10`;
    $('#kpi-quorum-note').textContent = online >= 6
      ? `${faultBudget} additional device failure${faultBudget === 1 ? '' : 's'} tolerated`
      : `Quorum lost (${6 - online} more needed to read)`;
    $('#kpi-avail').textContent = online >= 6 ? (offline === 0 ? '99.959%' : `${(99.959 - offline * 0.08).toFixed(3)}%`) : '0.000%';

    $('#node-grid').innerHTML = state.nodes.map((n, idx) => {
      const chip = n.status === 'online'
        ? '<span class="chip chip-green">Online</span>'
        : n.status === 'bitrot'
          ? '<span class="chip chip-gold">Bit-Rot</span>'
          : n.status === 'quarantined'
            ? '<span class="chip chip-violet">Quarantined</span>'
            : '<span class="chip chip-red">Offline</span>';
      const actionLabel = n.status === 'online' ? 'Take Offline' : 'Bring Online';
      return `
        <div class="node-card">
          <div class="node-info">
            <div class="node-name">
              <span class="dot ${n.status === 'online' ? 'dot-green' : n.status === 'bitrot' ? 'dot-gold' : n.status === 'quarantined' ? 'dot-violet' : 'dot-red'}"></span>
              <span>${escapeHtml(n.name)}</span>
              ${chip}
            </div>
            <div class="node-sub">${escapeHtml(n.role)} · ${escapeHtml(n.transport)} · Shard ${SHARD_LABELS[idx].id}</div>
          </div>
          <button class="btn btn-sm" type="button" data-toggle-node="${idx}">${actionLabel}</button>
        </div>`;
    }).join('');

    $$('[data-toggle-node]').forEach((btn) => {
      btn.addEventListener('click', () => toggleNode(Number(btn.dataset.toggleNode)));
    });

    if (state.view === 'swarm') {
      drawHive(performance.now());
    }
  }

  function renderImmune() {
    const chip = $('#immune-state-chip');
    if (state.immuneTripped) {
      chip.textContent = 'DELETE-STORM SHIELD TRIPPED · WORM LOCKED';
      chip.className = 'chip chip-red';
    } else {
      chip.textContent = 'SHIELD ARMED';
      chip.className = 'chip chip-green';
    }

    $('#immune-log').innerHTML = state.events.map((ev) => {
      const dot = ev.level === 'error' ? 'dot-red' : ev.level === 'warn' ? 'dot-gold' : ev.level === 'violet' ? 'dot-violet' : 'dot-green';
      return `
        <div class="event-item">
          <span class="dot ${dot}" style="margin-top:5px"></span>
          <span class="event-time">${ev.time}</span>
          <span class="event-msg">${escapeHtml(ev.msg)}</span>
        </div>`;
    }).join('');

    $('#worm-list').innerHTML = state.wormSnapshots.map((s) => `
      <div class="event-item" style="justify-content:space-between;align-items:center">
        <div>
          <div style="font-weight:600">${escapeHtml(s.label)} <span class="mono" style="font-size:11px;color:var(--ink-3)">${escapeHtml(s.id)}</span></div>
          <div style="font-size:11.5px;color:var(--ink-2)">${s.objects} immutable objects · HLC ${s.hlc} · Retention until ${s.lockedUntil}</div>
        </div>
        <span class="chip chip-green">WORM</span>
      </div>`).join('');
  }

  function renderCli() {
    const obj = getSelectedObject() || { bucket: 'family-photos', key: 'family-trip-4k.mov', size: 1024, etag: '"demo"' };
    $('#cli-target-chip').textContent = `s3://${obj.bucket}/${obj.key}`;

    $$('.cli-tool-btn').forEach((b) => {
      const active = b.dataset.tool === state.cliTool;
      b.classList.toggle('btn-primary', active);
    });

    const snippets = {
      aws: `# Start your local S3-Hive node (zero cloud rent, ~87 MiB RSS)
s3-hive serve --port 9000 --data-dir ~/.s3-hive

# Point standard AWS CLI v2 straight at your swarm
export AWS_ACCESS_KEY_ID=s3hive-local
export AWS_SECRET_ACCESS_KEY=s3hive-secret

aws --endpoint-url http://127.0.0.1:9000 s3 cp ./${obj.key} s3://${obj.bucket}/${obj.key}
aws --endpoint-url http://127.0.0.1:9000 s3 ls s3://${obj.bucket}/ --human-readable`,

      rclone: `# Add S3-Hive as a native S3 remote in ~/.config/rclone/rclone.conf
[s3hive]
type = s3
provider = Other
access_key_id = s3hive-local
secret_access_key = s3hive-secret
endpoint = http://127.0.0.1:9000
force_path_style = true

# Sync a directory with BLAKE3 integrity + RS(6,4)+LRC durability
rclone sync ~/Photos s3hive:${obj.bucket} --progress`,

      restic: `# Encrypted deduplicated backups stored across your own Macs, NAS, and phones
export RESTIC_REPOSITORY=s3:http://127.0.0.1:9000/${obj.bucket}
export AWS_ACCESS_KEY_ID=s3hive-local
export AWS_SECRET_ACCESS_KEY=s3hive-secret

restic init
restic backup ~/Documents ~/Projects
restic snapshots`,
    };

    $('#cli-snippet').textContent = snippets[state.cliTool];
    runS3WireSim('head');
  }

  function runS3WireSim(kind) {
    const obj = getSelectedObject() || { bucket: 'family-photos', key: 'family-trip-4k.mov', size: 428510208, etag: '"9a4f7c12d80e6b31f44e8c92"', modified: '2026-12-22T18:40:12Z' };
    const online = onlineNodesCount();
    const responses = {
      head: `> HEAD /${obj.bucket}/${obj.key} HTTP/1.1
> Host: 127.0.0.1:9000
> Authorization: AWS4-HMAC-SHA256 Credential=s3hive-local/20261223/us-east-1/s3/aws4_request

< HTTP/1.1 200 OK
< Content-Length: ${obj.size}
< ETag: ${obj.etag}
< Last-Modified: Tue, 22 Dec 2026 18:40:12 GMT
< Accept-Ranges: bytes
< x-s3hive-erasure: RS(6,4)+LRC (${online}/10 shards online)
< x-s3hive-metadata-latency: 0.4ms (O(1) redb lookup — zero shard decode)`,

      range: `> GET /${obj.bucket}/${obj.key} HTTP/1.1
> Range: bytes=0-65535
> If-Range: ${obj.etag}

< HTTP/1.1 ${online >= 6 ? '206 Partial Content' : '503 Service Unavailable'}
< Content-Range: bytes 0-65535/${obj.size}
< Content-Length: 65536
< ETag: ${obj.etag}
< x-s3hive-stripe-seek: stripe #0 only (O(1) 4 MiB stripe seek)`,

      ifnone: `> GET /${obj.bucket}/${obj.key} HTTP/1.1
> If-None-Match: ${obj.etag}

< HTTP/1.1 304 Not Modified
< ETag: ${obj.etag}
< x-s3hive-bytes-decoded: 0 (RFC 9110 §13.2.2 short-circuit before erasure decode)`,

      put: `> PUT /${obj.bucket}/${obj.key} HTTP/1.1
> If-None-Match: *
> Content-Length: 4096

< HTTP/1.1 412 Precondition Failed
< Content-Type: application/xml

<?xml version="1.0" encoding="UTF-8"?>
<Error>
  <Code>PreconditionFailed</Code>
  <Message>At least one of the pre-conditions you specified did not hold</Message>
  <Key>${obj.key}</Key>
</Error>`,
    };
    $('#s3-wire-output').textContent = responses[kind] || responses.head;
  }

  function renderAll() {
    renderTour();
    renderRail();
    renderDrive();
    renderSwarm();
    renderImmune();
    if (state.view === 'cli') renderCli();
  }

  function triggerBurstAnimation(label, onDone) {
    const dock = $('#burst-dock');
    const lbl = $('#burst-label');
    const fill = $('#burst-fill');
    const pct = $('#burst-pct');
    dock.classList.add('active');
    lbl.textContent = label;
    spawnBees(10, '#38bdf8');

    let progress = 12;
    fill.style.width = `${progress}%`;
    pct.textContent = `${progress}%`;

    const timer = setInterval(() => {
      progress = Math.min(100, progress + 22);
      fill.style.width = `${progress}%`;
      pct.textContent = `${progress}%`;
      if (progress >= 100) {
        clearInterval(timer);
        setTimeout(() => {
          dock.classList.remove('active');
          if (onDone) onDone();
        }, 260);
      }
    }, 90);
  }

  async function computeLocalDigest(file) {
    try {
      if (window.crypto && window.crypto.subtle) {
        const slice = await file.slice(0, Math.min(file.size, 2 * 1024 * 1024)).arrayBuffer();
        const digest = await window.crypto.subtle.digest('SHA-256', slice);
        const hex = Array.from(new Uint8Array(digest)).map((b) => b.toString(16).padStart(2, '0')).join('');
        return hex.slice(0, 32);
      }
    } catch (_) {
      // Fallback for non-secure contexts
    }
    return Array.from({ length: 32 }, () => Math.floor(Math.random() * 16).toString(16)).join('');
  }

  async function ingestFiles(fileList) {
    const files = Array.from(fileList || []);
    if (!files.length) return;
    if (state.lane === 'vault' && !state.vaultUnlocked) {
      state.vaultUnlocked = true;
    }

    for (const f of files) {
      const hex = await computeLocalDigest(f);
      const { ext, cls } = extBadge(f.name);
      const newObj = {
        id: `obj-${Date.now()}-${Math.floor(Math.random() * 999)}`,
        bucket: state.bucket,
        lane: state.lane,
        key: f.name,
        size: f.size || 2048,
        ext,
        badge: cls,
        hash: `b3:${hex}`,
        etag: `"${hex.slice(0, 24)}"`,
        modified: new Date().toISOString(),
        encrypted: state.lane === 'vault',
      };

      triggerBurstAnimation(
        state.lane === 'local'
          ? `Pinning ${f.name} locally with FastCDC...`
          : `RS(6,4)+LRC sharding ${f.name} across ${onlineNodesCount()} hosts...`,
        () => {
          state.objects.unshift(newObj);
          state.selectedId = newObj.id;
          addEvent('ok', `Uploaded ${f.name} (${formatBytes(newObj.size)}) -> ${state.lane === 'local' ? 'Local Only' : '10 RS(6,4)+LRC shards verified'}.`);
          markTourDone(0);
          renderAll();
          showToast(`Striped ${f.name} into 6 data + 4 parity shards (local browser RAM only).`);
        }
      );
    }
  }

  function uploadSampleClip() {
    const num = state.objects.length + 1;
    const name = `drone-coastline-4k-${num}.mp4`;
    const fakeHex = Array.from({ length: 32 }, () => Math.floor(Math.random() * 16).toString(16)).join('');
    if (state.lane === 'vault' && !state.vaultUnlocked) state.vaultUnlocked = true;

    triggerBurstAnimation(`RS(6,4)+LRC encoding ${name} (142.8 MB) across 10 devices...`, () => {
      const obj = {
        id: `obj-${Date.now()}`,
        bucket: state.bucket,
        lane: state.lane,
        key: name,
        size: 149_736_652,
        ext: 'MP4',
        badge: 'vid',
        hash: `b3:${fakeHex}`,
        etag: `"${fakeHex.slice(0, 24)}"`,
        modified: new Date().toISOString(),
        encrypted: state.lane === 'vault',
      };
      state.objects.unshift(obj);
      state.selectedId = obj.id;
      addEvent('ok', `Uploaded ${name} -> 6 data + 2 global parity + 2 LRC local parity shards.`);
      markTourDone(0);
      renderAll();
      showToast(`Uploaded ${name} — 10 shards distributed with BLAKE3 verification.`);
    });
  }

  function toggleNode(idx) {
    const node = state.nodes[idx];
    if (!node) return;
    if (node.status === 'online') {
      node.status = 'offline';
      addEvent('warn', `${node.name} went offline (${onlineNodesCount()}/10 shards remaining).`);
      showToast(`${node.name} offline — ${onlineNodesCount()}/10 quorum ${onlineNodesCount() >= 6 ? 'still readable!' : 'LOST (<6 shards)!'}`, onlineNodesCount() >= 6 ? 'warn' : 'error');
    } else {
      node.status = 'online';
      addEvent('ok', `${node.name} rejoined swarm via iroh QUIC (${onlineNodesCount()}/10 online).`);
      showToast(`${node.name} back online (${onlineNodesCount()}/10).`);
    }
    renderAll();
  }

  function killThreeDevices() {
    const targets = [0, 3, 4]; // MacBook Pro, Workstation PC, iPhone 16 Pro
    targets.forEach((i) => { state.nodes[i].status = 'offline'; });
    addEvent('warn', `Chaos drill: 3 devices dropped offline (MacBook Pro, Workstation PC, iPhone 16 Pro). Quorum holds at ${onlineNodesCount()}/10!`);
    markTourDone(2);
    renderAll();
    showToast(`3 devices killed! Quorum holds at ${onlineNodesCount()}/10 — every file remains 100% readable.`, 'warn');
  }

  function healAllShards() {
    const damaged = state.nodes.filter((n) => n.status !== 'online');
    if (!damaged.length) {
      showToast('All 10/10 swarm cells are already healthy and verified.');
      return;
    }
    spawnBees(14, '#3fb950');
    triggerBurstAnimation(`Macrophage LRC repairing ${damaged.length} missing shard(s) (-93.3% traffic)...`, () => {
      state.nodes.forEach((n) => { n.status = 'online'; });
      addEvent('ok', `Macrophage LRC healed ${damaged.length} cell(s) using local parity group — zero data loss, -93.3% repair bandwidth.`);
      markTourDone(3);
      renderAll();
      showToast(`Healed ${damaged.length} device(s) via Local Reconstruction Codes — 10/10 healthy!`);
    });
  }

  function injectBitRot() {
    state.nodes[7].status = 'bitrot';
    addEvent('warn', 'Bit-rot detected on Garage Pi 5 (shard P1 BLAKE3 digest mismatch). Macrophage queued repair.');
    renderAll();
    showToast('Silent bit-rot detected on Garage Pi 5 by BLAKE3 scrub — click Heal to reconstruct.', 'warn');
  }

  function triggerRansomwareStorm() {
    state.immuneTripped = true;
    state.nodes[3].status = 'quarantined';
    addEvent('error', 'RANSOMWARE DELETE-STORM DETECTED: Workstation PC issued 25 DELETE calls in 1.8s.');
    addEvent('violet', 's3-fly-immune quarantined Workstation PC and locked immutable WORM snapshot worm-20261223-0500.');
    markTourDone(4);
    renderAll();
    showToast('Ransomware Delete-Storm blocked! Rogue peer quarantined & WORM snapshot preserved.', 'violet');
  }

  function restoreWormSnapshot() {
    state.immuneTripped = false;
    state.nodes.forEach((n) => { if (n.status === 'quarantined') n.status = 'online'; });
    addEvent('ok', 'Restored immutable WORM snapshot worm-20261223-0500 and lifted quarantine after key rotation.');
    renderAll();
    showToast('WORM snapshot restored — all objects intact and Immune Shield re-armed.');
  }

  function handleRowAction(action, id) {
    const obj = state.objects.find((o) => o.id === id);
    if (!obj) return;
    state.selectedId = id;
    if (action === 'verify') {
      const online = onlineNodesCount();
      if (obj.lane !== 'local' && online < 6) {
        showToast(`Cannot read ${obj.key}: only ${online}/10 shards online (need 6). Heal or restore hosts first.`, 'error');
      } else {
        spawnBees(8, '#fbbf24');
        showToast(`Verified ${obj.key} (${obj.hash.slice(0, 18)}…) — ${obj.lane === 'local' ? 'Local checksum valid' : `${online}/10 shards reconstructed cleanly`}.`);
      }
      renderDrive();
    } else if (action === 'cli') {
      switchView('cli');
      renderCli();
    } else if (action === 'delete') {
      if (state.immuneTripped) {
        showToast('Delete blocked by WORM Shield! Restore or disarm the Immune Shield first.', 'error');
        return;
      }
      state.objects = state.objects.filter((o) => o.id !== id);
      addEvent('warn', `Deleted s3://${obj.bucket}/${obj.key} (recoverable from WORM snapshot).`);
      renderAll();
      showToast(`Deleted ${obj.key} (preserved inside WORM snapshots).`, 'warn');
    }
  }

  function resetSandbox() {
    state.nodes = INITIAL_NODES();
    state.objects = INITIAL_OBJECTS();
    state.selectedId = 'obj-1';
    state.bucket = 'family-photos';
    state.lane = 'shared';
    state.vaultUnlocked = false;
    state.immuneTripped = false;
    state.search = '';
    $('#search-input').value = '';
    state.events = [];
    addEvent('ok', 'Sandbox reset to clean 10-node RS(6,4)+LRC baseline.');
    renderAll();
    showToast('Sandbox reset to clean 10-node baseline.');
  }

  /* =========================================================================
     3D Extruded Honeycomb Canvas (docs/DESIGN_LANGUAGE.md)
     ========================================================================= */
  const canvas = $('#hive-canvas');
  const ctx = canvas.getContext('2d');
  let hexCenters = [];
  const reducedMotion = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;

  function spawnBees(count, color) {
    if (reducedMotion) return;
    for (let i = 0; i < count; i++) {
      const from = Math.floor(Math.random() * 10);
      let to = Math.floor(Math.random() * 10);
      if (to === from) to = (to + 1) % 10;
      state.bees.push({ from, to, t: 0, speed: 0.015 + Math.random() * 0.018, color });
    }
    if (state.bees.length > 24) {
      state.bees.splice(0, state.bees.length - 24);
    }
  }

  function resizeHiveCanvas() {
    const wrap = canvas.parentElement;
    if (!wrap) return;
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const w = wrap.clientWidth || 720;
    const h = wrap.clientHeight || 360;
    canvas.width = Math.round(w * dpr);
    canvas.height = Math.round(h * dpr);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

    // 10 nodes in 2 staggered honeycomb rows (5 top, 5 bottom)
    hexCenters = [];
    const padX = Math.max(68, w * 0.11);
    const stepX = (w - padX * 2) / 4.4;
    const rowY1 = h * 0.37;
    const rowY2 = h * 0.69;
    for (let i = 0; i < 10; i++) {
      const row = i < 5 ? 0 : 1;
      const col = i % 5;
      const x = padX + col * stepX + (row === 1 ? stepX * 0.42 : 0);
      const y = row === 0 ? rowY1 : rowY2;
      hexCenters.push({ x, y, r: Math.min(34, Math.max(22, stepX * 0.25)) });
    }
  }

  function hexPoints(cx, cy, r, yScale) {
    const pts = [];
    for (let k = 0; k < 6; k++) {
      const a = (Math.PI / 3) * k - Math.PI / 6;
      pts.push([cx + r * Math.cos(a), cy + r * Math.sin(a) * yScale]);
    }
    return pts;
  }

  function drawPoly(pts, fill, stroke, lineWidth = 1) {
    ctx.beginPath();
    pts.forEach(([x, y], idx) => (idx === 0 ? ctx.moveTo(x, y) : ctx.lineTo(x, y)));
    ctx.closePath();
    if (fill) { ctx.fillStyle = fill; ctx.fill(); }
    if (stroke) { ctx.strokeStyle = stroke; ctx.lineWidth = lineWidth; ctx.stroke(); }
  }

  function drawHive(ts) {
    if (!canvas.width) resizeHiveCanvas();
    const w = canvas.clientWidth || 720;
    const h = canvas.clientHeight || 360;

    // Cosmic velvet obsidian sky + subtle aurora horizon (docs/DESIGN_LANGUAGE.md)
    ctx.fillStyle = '#0b0a12';
    ctx.fillRect(0, 0, w, h);

    const g1 = ctx.createRadialGradient(w * 0.2, h * 0.1, 10, w * 0.2, h * 0.1, w * 0.55);
    g1.addColorStop(0, 'rgba(91, 33, 182, 0.26)');
    g1.addColorStop(1, 'rgba(11, 10, 18, 0)');
    ctx.fillStyle = g1;
    ctx.fillRect(0, 0, w, h);

    const g2 = ctx.createRadialGradient(w * 0.78, h * 0.14, 10, w * 0.78, h * 0.14, w * 0.5);
    g2.addColorStop(0, 'rgba(217, 119, 6, 0.20)');
    g2.addColorStop(1, 'rgba(11, 10, 18, 0)');
    ctx.fillStyle = g2;
    ctx.fillRect(0, 0, w, h);

    // Subtle 3D perspective floor grid
    ctx.strokeStyle = 'rgba(255, 255, 255, 0.045)';
    ctx.lineWidth = 1;
    const horizonY = h * 0.18;
    for (let i = -5; i <= 5; i++) {
      ctx.beginPath();
      ctx.moveTo(w * 0.5 + i * 32, horizonY);
      ctx.lineTo(w * 0.5 + i * 165, h);
      ctx.stroke();
    }
    for (let r = 1; r <= 5; r++) {
      const y = horizonY + ((h - horizonY) * (r * r)) / 25;
      ctx.beginPath();
      ctx.moveTo(0, y);
      ctx.lineTo(w, y);
      ctx.stroke();
    }

    // Mesh links between adjacent online cells
    ctx.strokeStyle = 'rgba(56, 189, 248, 0.14)';
    ctx.lineWidth = 1;
    for (let i = 0; i < hexCenters.length; i++) {
      if (state.nodes[i].status !== 'online') continue;
      for (let j = i + 1; j < hexCenters.length; j++) {
        if (state.nodes[j].status !== 'online') continue;
        const dx = hexCenters[i].x - hexCenters[j].x;
        const dy = hexCenters[i].y - hexCenters[j].y;
        if (Math.hypot(dx, dy) < w * 0.27) {
          ctx.beginPath();
          ctx.moveTo(hexCenters[i].x, hexCenters[i].y);
          ctx.lineTo(hexCenters[j].x, hexCenters[j].y);
          ctx.stroke();
        }
      }
    }

    const pulse = reducedMotion ? 0 : Math.sin(ts * 0.003);

    // Draw 3D Extruded Hexagonal Prisms
    hexCenters.forEach((c, idx) => {
      const node = state.nodes[idx];
      const yScale = 0.62;
      const extrude = node.status === 'offline' ? 7 : 20 + (node.shards % 6) * 2;
      const basePts = hexPoints(c.x, c.y + 8, c.r, yScale);
      const topPts = hexPoints(c.x, c.y + 8 - extrude, c.r, yScale);

      // Floor shadow
      drawPoly(hexPoints(c.x, c.y + 12, c.r * 1.06, yScale), 'rgba(0,0,0,0.45)', null);

      const palette = {
        online: { top: '#1c2b24', rim: '#34d399', sideL: '#1b3b30', sideC: '#152b25', sideR: '#0f1e1b', core: '#34d399' },
        bitrot: { top: '#2f2310', rim: '#fbbf24', sideL: '#4a3210', sideC: '#33220b', sideR: '#201507', core: '#fbbf24' },
        offline: { top: '#221319', rim: '#fb7185', sideL: '#361520', sideC: '#240f17', sideR: '#16090e', core: '#fb7185' },
        quarantined: { top: '#241736', rim: '#c084fc', sideL: '#3a2257', sideC: '#29173e', sideR: '#180e26', core: '#c084fc' },
      }[node.status];

      // 3 visible vertical faces (indices 1-2, 2-3, 3-4)
      const faces = [
        { a: 1, b: 2, fill: palette.sideR },
        { a: 2, b: 3, fill: palette.sideC },
        { a: 3, b: 4, fill: palette.sideL },
      ];
      faces.forEach((f) => {
        drawPoly([topPts[f.a], topPts[f.b], basePts[f.b], basePts[f.a]], f.fill, 'rgba(255,255,255,0.06)', 0.8);
      });

      // Top cap
      drawPoly(topPts, palette.top, palette.rim, node.status === 'online' ? 1.5 : 1.8);

      // Inner crystal + high-contrast shard badge
      drawPoly(hexPoints(c.x, c.y + 8 - extrude, c.r * (0.44 + pulse * 0.02), yScale), palette.core, null);

      // Labels (high-contrast dark obsidian ink on luminous crystal)
      ctx.fillStyle = '#0b0a12';
      ctx.font = '700 10.5px ui-monospace, SFMono-Regular, Menlo, monospace';
      ctx.textAlign = 'center';
      ctx.fillText(SHARD_LABELS[idx].id, c.x, c.y + 11.5 - extrude);

      ctx.fillStyle = '#c4c7d9';
      ctx.font = '500 11px -apple-system, BlinkMacSystemFont, sans-serif';
      const shortName = node.name.length > 15 ? `${node.name.slice(0, 14)}…` : node.name;
      ctx.fillText(shortName, c.x, c.y + 34);
    });

    // Animated shard transfer bees
    for (let i = state.bees.length - 1; i >= 0; i--) {
      const b = state.bees[i];
      b.t += b.speed;
      if (b.t >= 1) {
        state.bees.splice(i, 1);
        continue;
      }
      const p0 = hexCenters[b.from];
      const p1 = hexCenters[b.to];
      const x = p0.x + (p1.x - p0.x) * b.t;
      const arc = Math.sin(b.t * Math.PI) * 34;
      const y = p0.y + (p1.y - p0.y) * b.t - 18 - arc;
      ctx.beginPath();
      ctx.arc(x, y, 3.2, 0, Math.PI * 2);
      ctx.fillStyle = b.color;
      ctx.fill();
    }

    if (state.view === 'swarm' && (!reducedMotion || state.bees.length > 0)) {
      requestAnimationFrame(drawHive);
    }
  }

  canvas.addEventListener('click', (e) => {
    const rect = canvas.getBoundingClientRect();
    const x = e.clientX - rect.left;
    const y = e.clientY - rect.top;
    for (let i = 0; i < hexCenters.length; i++) {
      const c = hexCenters[i];
      if (Math.hypot(x - c.x, y - (c.y - 6)) <= c.r * 1.15) {
        toggleNode(i);
        break;
      }
    }
  });

  window.addEventListener('resize', () => {
    if (state.view === 'swarm') {
      resizeHiveCanvas();
      drawHive(performance.now());
    }
  });

  /* =========================================================================
     Event Bindings & Keyboard Shortcuts
     ========================================================================= */
  $$('.nav-btn, .mobile-nav-btn').forEach((btn) => {
    btn.addEventListener('click', () => switchView(btn.dataset.view));
  });

  $$('.lane-card').forEach((card) => {
    card.addEventListener('click', () => {
      state.lane = card.dataset.lane;
      renderDrive();
    });
  });

  $('#unlock-vault-btn').addEventListener('click', () => {
    state.vaultUnlocked = true;
    addEvent('violet', 'Private Vault unlocked locally via Argon2id 16-word seed (AES-256-GCM keys derived in browser RAM).');
    markTourDone(1);
    renderAll();
    showToast('Private Vault unlocked — viewing client-side encrypted objects.', 'violet');
  });

  $('#lock-vault-btn').addEventListener('click', () => {
    state.vaultUnlocked = false;
    renderDrive();
    showToast('Private Vault sealed and keys zeroized from memory.');
  });

  $('#search-input').addEventListener('input', (e) => {
    state.search = e.target.value;
    renderDrive();
  });

  $('#theme-btn').addEventListener('click', () => setTheme(!state.dark));

  // Drag & Drop local file upload
  const dropzone = $('#dropzone');
  const filePicker = $('#file-picker');
  $('#pick-file-btn').addEventListener('click', () => filePicker.click());
  filePicker.addEventListener('change', (e) => {
    ingestFiles(e.target.files);
    e.target.value = '';
  });
  $('#sample-upload-btn').addEventListener('click', uploadSampleClip);

  ['dragenter', 'dragover'].forEach((evt) => {
    dropzone.addEventListener(evt, (e) => {
      e.preventDefault();
      dropzone.classList.add('dragover');
    });
  });
  ['dragleave', 'drop'].forEach((evt) => {
    dropzone.addEventListener(evt, (e) => {
      e.preventDefault();
      dropzone.classList.remove('dragover');
    });
  });
  dropzone.addEventListener('drop', (e) => {
    ingestFiles(e.dataTransfer && e.dataTransfer.files);
  });

  $('#verify-selected-btn').addEventListener('click', () => handleRowAction('verify', state.selectedId));
  $('#inspector-reconstruct-btn').addEventListener('click', () => handleRowAction('verify', state.selectedId));
  $('#inspector-heal-btn').addEventListener('click', healAllShards);

  $('#rail-kill-btn').addEventListener('click', () => { switchView('swarm'); killThreeDevices(); });
  $('#rail-heal-btn').addEventListener('click', healAllShards);
  $('#rail-ransom-btn').addEventListener('click', () => { switchView('immune'); triggerRansomwareStorm(); });
  $('#rail-reset-btn').addEventListener('click', resetSandbox);

  $('#swarm-kill3-btn').addEventListener('click', killThreeDevices);
  $('#swarm-heal-btn').addEventListener('click', healAllShards);

  $('#drill-bitrot-btn').addEventListener('click', injectBitRot);
  $('#drill-ransom-btn').addEventListener('click', triggerRansomwareStorm);
  $('#drill-restore-btn').addEventListener('click', restoreWormSnapshot);

  $$('.cli-tool-btn').forEach((btn) => {
    btn.addEventListener('click', () => {
      state.cliTool = btn.dataset.tool;
      renderCli();
    });
  });

  $$('.s3-req-btn').forEach((btn) => {
    btn.addEventListener('click', () => runS3WireSim(btn.dataset.req));
  });

  $('#copy-cli-btn').addEventListener('click', async () => {
    const text = $('#cli-snippet').textContent;
    try {
      await navigator.clipboard.writeText(text);
      showToast(`Copied ${state.cliTool} commands to clipboard.`);
    } catch (_) {
      showToast('Select the command block to copy.', 'warn');
    }
  });

  // Guided Tour controls
  $('#tour-action-btn').addEventListener('click', () => {
    const step = state.tourStep;
    if (step === 0) {
      switchView('drive');
      state.lane = 'shared';
      uploadSampleClip();
    } else if (step === 1) {
      switchView('drive');
      state.lane = 'vault';
      state.vaultUnlocked = true;
      addEvent('violet', 'Tour: Unlocked Private Vault via demo 16-word Argon2id seed.');
      markTourDone(1);
      renderAll();
      showToast('Private Vault unlocked! Peers only store encrypted ciphertext.', 'violet');
    } else if (step === 2) {
      switchView('swarm');
      killThreeDevices();
    } else if (step === 3) {
      switchView('swarm');
      healAllShards();
    } else if (step === 4) {
      switchView('immune');
      triggerRansomwareStorm();
    }
  });

  $('#tour-next-btn').addEventListener('click', () => {
    state.tourStep = (state.tourStep + 1) % TOUR_STEPS.length;
    switchView(TOUR_STEPS[state.tourStep].view);
    renderTour();
  });

  $('#tour-hide-btn').addEventListener('click', () => {
    state.tourHidden = true;
    renderTour();
  });

  $('#tour-reopen-btn').addEventListener('click', () => {
    state.tourHidden = false;
    renderTour();
  });

  // Keyboard shortcuts modal
  const modal = $('#shortcuts-modal');
  function setModalOpen(open) {
    modal.classList.toggle('open', open);
    if (open) $('#shortcuts-close-btn').focus();
  }
  $('#shortcuts-btn').addEventListener('click', () => setModalOpen(true));
  $('#shortcuts-close-btn').addEventListener('click', () => setModalOpen(false));
  modal.addEventListener('click', (e) => { if (e.target === modal) setModalOpen(false); });

  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') {
      setModalOpen(false);
      return;
    }
    const tag = (document.activeElement && document.activeElement.tagName) || '';
    if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return;

    if (e.key === '?') {
      e.preventDefault();
      setModalOpen(!modal.classList.contains('open'));
    } else if (e.key === '/') {
      e.preventDefault();
      $('#search-input').focus();
    } else if (e.key === 't' || e.key === 'T') {
      setTheme(!state.dark);
    } else if (e.key === '1') {
      switchView('drive');
    } else if (e.key === '2') {
      switchView('swarm');
    } else if (e.key === '3') {
      switchView('immune');
    } else if (e.key === '4') {
      switchView('cli');
    } else if ((e.key === 'j' || e.key === 'k') && state.view === 'drive') {
      const list = visibleObjects();
      if (!list.length) return;
      const idx = Math.max(0, list.findIndex((o) => o.id === state.selectedId));
      const nextIdx = e.key === 'j' ? Math.min(list.length - 1, idx + 1) : Math.max(0, idx - 1);
      state.selectedId = list[nextIdx].id;
      renderDrive();
    }
  });

  // Boot
  setTheme(state.dark);
  addEvent('ok', 'Initialized 10-device RS(6,4)+LRC sandbox in local browser RAM.');
  addEvent('ok', 'WORM snapshot shield armed · BLAKE3 integrity verifier ready.');
  renderAll();
})();
