// The page script of report.html (no dependencies). Builds everything from the embedded JSON with textContent only: the data
// holds paths, test names and source code written by others.
(() => {
  'use strict';
  const D = JSON.parse(document.getElementById('data').textContent);
  const T = D.text;
  /** The text in the page's language (English, or Japanese with --lang ja) */
  const t = (en, ja) => (D.lang === 'ja' ? ja : en);
  const app = document.getElementById('app');

  /** h('div', { class: 'x', onclick }, child, ...): strings become text nodes */
  function h(tag, attrs, ...kids) {
    const e = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs || {})) {
      if (v === undefined || v === null || v === false) continue;
      if (k === 'class') e.className = v;
      else if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
      else e.setAttribute(k, v === true ? '' : v);
    }
    for (const c of kids.flat()) if (c !== undefined && c !== null && c !== false) e.append(c instanceof Node ? c : String(c));
    return e;
  }
  const pct = (c, t) => (t ? `${((c / t) * 100).toFixed(1)}%` : '-');
  const RISK_ORDER = { high: 0, review: 1, low: 2 };
  const riskBadge = (r) => (r ? h('span', { class: `badge b-${r.level}` }, T.risk[r.level]) : '');
  const files = new Map(D.files.map((f) => [f.file, f]));
  /** A "file:line[:col]" that is one of the sources becomes a link to the coverage view */
  function siteLink(site, prefix) {
    if (!site) return '';
    const m = /^(.*?):(\d+)(?::\d+)?$/.exec(site);
    const text = (prefix || '') + site;
    if (m && files.has(m[1])) return h('a', { href: `#cov:${m[1]}:${m[2]}`, class: 'mono' }, text);
    return h('span', { class: 'mono' }, text);
  }
  /** Where an operation came from: its site (a function of the tool: file#function), with the line it was at (a link to
   * the coverage view when the file has coverage); or the code that started its process */
  function siteOf(r) {
    if (!r.site) return siteLink(r.origin, STARTED_BY);
    const at = r.at && r.at !== r.site ? h('span', { class: 'at' }, ' ', siteLink(r.at)) : '';
    return h('span', { title: r.signature || undefined }, h('span', { class: 'mono' }, r.site), at);
  }

  // ---------------------------------------------------------------- sortable, filterable table
  /** detail(row): what a click on the row opens below it (null: nothing to open) */
  function table({ columns, rows, filters = [], search, sort, onRow, detail, empty = t('No rows', '該当なし'), toggles = [] }) {
    const state = { q: '', f: filters.map(() => ''), t: toggles.map((t) => !!t.on), key: sort?.key, dir: sort?.dir || 1 };
    const open = new Set();
    const count = h('span', { class: 'count' });
    const bar = h('div', { class: 'filters' });
    if (search) {
      bar.append(
        h('input', {
          type: 'search',
          placeholder: t('Filter (location, target, test name, ...)', '絞り込み(場所・宛先・テスト名など)'),
          oninput: (e) => {
            state.q = e.target.value.toLowerCase();
            render();
          },
        }),
      );
    }
    filters.forEach((f, i) => {
      const values = [...new Set(rows.map(f.value).filter((v) => v !== '' && v !== undefined))].sort((a, b) =>
        f.order ? f.order(a) - f.order(b) : String(a).localeCompare(String(b), 'ja'),
      );
      if (values.length < 2 && !f.always) return;
      bar.append(
        h(
          'label',
          {},
          f.label,
          h(
            'select',
            {
              onchange: (e) => {
                state.f[i] = e.target.value;
                render();
              },
            },
            h('option', { value: '' }, t('All', 'すべて')),
            values.map((v) => h('option', { value: v }, f.display ? f.display(v) : v)),
          ),
        ),
      );
    });
    toggles.forEach((t, i) =>
      bar.append(
        h(
          'label',
          {},
          h('input', {
            type: 'checkbox',
            checked: state.t[i],
            onchange: (e) => {
              state.t[i] = e.target.checked;
              render();
            },
          }),
          t.label,
        ),
      ),
    );
    bar.append(count);
    const thead = h('thead');
    const tbody = h('tbody');
    // Sorting and opening rows are buttons, so they work from the keyboard too (Tab, Enter, Space)
    const sortButtons = columns.map((c) =>
      c.sortable === false
        ? null
        : h('button', {
            type: 'button',
            class: 'sort',
            title: t('Sort', '並べ替え'),
            onclick: () => {
              if (state.key === c.key) state.dir = -state.dir;
              else {
                state.key = c.key;
                state.dir = c.num ? -1 : 1;
              }
              render();
            },
          }),
    );
    const ths = columns.map((c, i) => h('th', { class: c.sortable === false ? 'static' : undefined }, sortButtons[i] || c.label));
    thead.append(h('tr', {}, ths));
    /** The row whose toggle had the focus before a render: it gets it back */
    let focusRow = null;
    function render() {
      ths.forEach((th, i) => {
        const c = columns[i];
        const b = sortButtons[i];
        const sorted = state.key === c.key;
        if (b) b.replaceChildren(c.label, h('span', { class: 'arrow', 'aria-hidden': 'true' }, sorted ? (state.dir > 0 ? '▲' : '▼') : '↕'));
        if (b) th.setAttribute('aria-sort', sorted ? (state.dir > 0 ? 'ascending' : 'descending') : 'none');
        th.classList.toggle('sorted', sorted);
      });
      let list = rows.filter((r) => filters.every((f, i) => !state.f[i] || f.value(r) === state.f[i]));
      list = list.filter((r) => toggles.every((t, i) => !state.t[i] || t.test(r)));
      if (state.q) list = list.filter((r) => search(r).toLowerCase().includes(state.q));
      const col = columns.find((c) => c.key === state.key);
      if (col) {
        const v = col.sortValue || col.value;
        list = list.slice().sort((a, b) => {
          const x = v(a);
          const y = v(b);
          const d = typeof x === 'number' && typeof y === 'number' ? x - y : String(x ?? '').localeCompare(String(y ?? ''), 'ja', { numeric: true });
          return d * state.dir;
        });
      }
      count.textContent = t(`${list.length} / ${rows.length}`, `${list.length} / ${rows.length} 件`);
      let focusTarget = null;
      const rowsOf = (r) => {
        const d = detail ? detail(r) : null;
        const isOpen = open.has(r);
        const click = d
          ? () => {
              if (isOpen) open.delete(r);
              else open.add(r);
              focusRow = r;
              render();
            }
          : onRow
            ? () => onRow(r)
            : null;
        // The control of the row: open the calls below it, or go to the line
        const control = d
          ? h('button', { type: 'button', class: 'toggle', 'aria-expanded': isOpen ? 'true' : 'false', 'aria-label': isOpen ? t('Close the calls', '呼び出しを閉じる') : t('Show all calls', '呼び出しを全件表示'), onclick: (e) => (e.stopPropagation(), click()) }, isOpen ? '▾' : '▸')
          : onRow
            ? h('button', { type: 'button', class: 'toggle', 'aria-label': t('Open the location', '該当箇所を開く'), onclick: (e) => (e.stopPropagation(), click()) }, '→')
            : null;
        if (control && focusRow === r) focusTarget = control;
        const cells = columns.map((c, i) => h('td', { class: c.num ? 'num' : c.cls }, i === 0 && control ? control : '', c.render ? c.render(r) : (c.value(r) ?? '')));
        const tr = h(
          'tr',
          { class: click ? `click${isOpen ? ' open' : ''}` : undefined, title: d ? t('Click to show all calls', 'クリックで呼び出しを全件表示') : undefined, onclick: click ? (e) => !e.target.closest('a, button') && click() : undefined },
          cells,
        );
        return d && isOpen ? [tr, h('tr', { class: 'detail' }, h('td', { colspan: columns.length }, d))] : [tr];
      };
      tbody.replaceChildren(...(list.length ? list.flatMap(rowsOf) : [h('tr', {}, h('td', { colspan: columns.length, class: 'empty' }, empty))]));
      if (focusTarget) focusTarget.focus();
      focusRow = null;
    }
    render();
    return h('div', {}, bar, h('div', { class: 'tablewrap' }, h('table', {}, thead, tbody)));
  }

  const examples = (list, cls) => (list || []).map((t) => h('span', { class: `ex ${cls || ''}` }, t));
  /** The examples, and how many more there are (all of them are in the row's calls) */
  const distinct = (calls, key) => new Set((calls || []).map((c) => c[key]).filter((v) => v !== undefined && v !== '')).size;
  const more = (shown, total) => (total > shown ? h('span', { class: 'more' }, t(`and ${total - shown} more`, `ほか ${total - shown} 件`)) : '');
  const examplesOf = (r, key, cls) => {
    const list = key === 'target' ? r.targets : r.tests;
    return [...examples(list, cls), more((list || []).length, distinct(r.calls, key))];
  };
  /** Every distinct call of a row: the target, the test and the arguments, and how often */
  const callsOf = (r) => {
    if (!r.calls || !r.calls.length) return null;
    const total = r.calls.reduce((n, c) => n + c.count, 0) + (r.callsOmitted || 0);
    return h(
      'div',
      { class: 'calls' },
      h(
        'div',
        { class: 'k' },
        t(`${r.calls.length} distinct calls (${total} in all; by target, test and arguments)`, `呼び出し ${r.calls.length} 種類(全 ${total} 回。宛先・テスト・引数ごと)`),
        r.callsOmitted ? t(`. ${r.callsOmitted} more were left out, past ${r.calls.length} distinct calls`, `。ほか ${r.callsOmitted} 回は ${r.calls.length} 種類を超えたので省略`) : '',
      ),
      h(
        'table',
        {},
        h('thead', {}, h('tr', {}, h('th', {}, t('Target', '宛先')), h('th', {}, t('Test', 'テスト')), h('th', {}, t('Arguments', '引数')), h('th', { class: 'num' }, t('Count', '回数')))),
        h(
          'tbody',
          {},
          r.calls.map((c) =>
            h('tr', {}, h('td', { class: 'mono' }, c.target), h('td', {}, c.test || ''), h('td', { class: 'mono' }, c.params || ''), h('td', { class: 'num' }, c.count)),
          ),
        ),
      ),
    );
  };
  const callsText = (r) => (r.calls || []).map((c) => [c.target, c.test, c.params].join(' ')).join(' ');

  // ---------------------------------------------------------------- header
  const S = D.summary;
  const fails = D.findings.filter((f) => f.fail);
  const news = D.findings.filter((f) => f.rule === 'new');
  const notSeen = D.findings.filter((f) => f.rule === 'not-seen');
  const otherFails = fails.filter((f) => f.rule !== 'new');
  const reports = D.findings.filter((f) => !f.fail && f.rule !== 'not-seen');
  const exclusions = D.files.flatMap((f) => f.ignored.map((g) => ({ ...g, file: f.file })));
  const missed = D.files.flatMap((f) => f.missed.map((m) => ({ ...m, file: f.file })));
  const card = (k, v, sub, cls) => h('div', { class: `card ${cls || ''}` }, h('div', { class: 'k' }, k), h('div', { class: 'v' }, v, sub ? h('small', {}, sub) : ''));
  app.append(
    h(
      'header',
      {},
      h('h1', {}, `pawtrail: ${D.tool}`),
      h(
        'div',
        { class: 'sub' },
        t(
          `Generated ${new Date(D.generatedAt).toLocaleString('en-US')} · records: JS hook ${S.hookEvents} / strace ${S.straceEvents} · processes ${S.processes} (${S.hookedProcesses} with the JS hook)`,
          `生成 ${new Date(D.generatedAt).toLocaleString('ja-JP')} ・ 記録 JS フック ${S.hookEvents} 件 / strace ${S.straceEvents} 件 ・ プロセス ${S.processes}(JS フックあり ${S.hookedProcesses})`,
        ),
      ),
      S.cutStacks
        ? h(
            'div',
            { class: 'sub warn' },
            t(
              `${S.cutStacks} operations whose origin could not be told because strace could follow their stack only part of the way (judged as operations of a process without the JS hook; for Rust, build with -C force-frame-pointers=yes so that it can follow them)`,
              `strace がスタックを途中までしか辿れず、発生箇所を決められなかった操作 ${S.cutStacks} 件(JS フックの無いプロセスの操作として判定。Rust なら -C force-frame-pointers=yes でビルドすると辿れる)`,
            ),
          )
        : '',
    ),
    h(
      'div',
      { class: 'cards' },
      card(t('Verdict', '判定'), fails.length ? t(`${fails.length} failures`, `失敗 ${fails.length}`) : t('No failures', '失敗なし'), '', fails.length ? 'bad' : 'ok'),
      card(t('Observed external operations', '観測した外部操作'), D.captures.reduce((n, c) => n + c.count, 0), t(`${D.captures.length} rows`, `${D.captures.length} 行`)),
      S.lines ? card(t('Lines', '行'), pct(S.lines.covered, S.lines.total), `${S.lines.covered} / ${S.lines.total}`) : '',
      S.functions ? card(t('Functions', '関数'), pct(S.functions.covered, S.functions.total), `${S.functions.covered} / ${S.functions.total}`) : '',
      S.branches ? card(t('Branches', '分岐'), pct(S.branches.covered, S.branches.total), `${S.branches.covered} / ${S.branches.total}`) : '',
      card(
        t('Exclusions', '除外'),
        exclusions.length,
        `${T.risk.high} ${exclusions.filter((g) => g.risk?.level === 'high').length} ${t('·', '・')} ${T.risk.review} ${exclusions.filter((g) => g.risk?.level === 'review').length}`,
      ),
      card(t('Differences', '違い'), news.length + notSeen.length, t(`new ${news.length} · unused ${notSeen.length}`, `新しい操作 ${news.length} ・ 使われなかった項目 ${notSeen.length}`), news.length ? 'bad' : ''),
      card(t('Snapshot', 'スナップショット'), `${S.entriesSeen} / ${S.entries}`, t('entries used in this run', 'この実行で使われた項目')),
    ),
  );

  // ---------------------------------------------------------------- tabs
  const tabs = [
    { id: 'diff', label: t('Differences', '違い'), n: news.length + notSeen.length, bad: news.length > 0, build: buildDiff },
    { id: 'summary', label: t('Other verdicts', 'ほかの判定'), n: otherFails.length, bad: otherFails.length > 0, build: buildSummary },
    { id: 'snap', label: t('Snapshot', 'スナップショット'), n: D.entries.length, build: buildSnapshot },
    { id: 'trust', label: t('Trust', '信頼性'), build: buildTrust },
    { id: 'ops', label: t('Observed operations', '観測された外部操作'), n: D.captures.length, build: buildOps },
    { id: 'excl', label: t('Exclusions', '除外'), n: exclusions.length, build: buildExclusions },
    { id: 'cov', label: t('Coverage', 'カバレッジ'), n: missed.length || undefined, bad: missed.length > 0, build: buildCoverage },
  ];
  const nav = h('nav', { class: 'tabs' });
  const main = h('main');
  app.append(nav, main);
  const built = new Map();
  function show(id, arg) {
    const tab = tabs.find((t) => t.id === id) || tabs[0];
    nav.querySelectorAll('a').forEach((a) => a.classList.toggle('on', a.dataset.id === tab.id));
    if (!built.has(tab.id)) built.set(tab.id, tab.build());
    const view = built.get(tab.id);
    main.replaceChildren(view.el);
    if (view.go) view.go(arg);
  }
  for (const t of tabs)
    nav.append(h('a', { href: `#${t.id}`, 'data-id': t.id }, t.label, t.n !== undefined ? h('span', { class: `n ${t.bad ? 'bad' : ''}` }, t.n) : ''));
  function route() {
    const hash = decodeURIComponent(location.hash.slice(1));
    const [id, ...rest] = hash.split(':');
    show(id || 'diff', rest.join(':'));
  }
  window.addEventListener('hashchange', route);

  // ---------------------------------------------------------------- verdicts
  const FUNCTION = t('function', '関数');
  const BRANCH = t('branch', '分岐');
  // ---------------------------------------------------------------- differences from the snapshot
  const numCol = { key: 'number', label: '#', num: true, value: (f) => f.number, cls: 'nw' };
  function buildDiff() {
    const el = h(
      'section',
      {},
      h(
        'p',
        { class: 'lead' },
        t(
          'What the tests did that the snapshot (pawtrail.snap) does not say, and what it says that the tests did not do. This page only shows them: accept or remove them in the terminal, by number, and commit pawtrail.snap with the change.',
          'テストがしたのにスナップショット(pawtrail.snap)に無いことと、スナップショットにあるのにテストがしなかったことです。このページは見せるだけです。承認と削除は端末で番号を指定して行い、pawtrail.snap を変更と一緒にコミットします。',
        ),
      ),
      h('pre', { class: 'cmd' }, 'pawtrail accept <n>… [--as <pattern>] [--reason <text>]\npawtrail prune <n>…'),
      h('h2', {}, t(`New operations (${news.length}): failures`, `新しい操作(${news.length} 件): 失敗`)),
      news.length
        ? table({
            columns: [
              numCol,
              { key: 'site', label: t('Site', '場所'), value: (f) => f.site || '', render: siteOf, cls: 'mid' },
              { key: 'kind', label: t('Kind', '種類'), value: (f) => f.kind || '' },
              { key: 'via', label: t('Via', '経由'), value: (f) => f.pkg || '' },
              { key: 'entry', label: t('Entry target', '項目の対象'), value: (f) => f.entry.target, render: (f) => h('span', { class: 'mono' }, f.entry.target), cls: 'wide' },
              { key: 'target', label: t('Targets (examples)', '宛先(例)'), value: (f) => (f.targets || []).join(' '), render: (f) => examplesOf(f, 'target'), cls: 'wide' },
              { key: 'tests', label: t('Test (examples)', 'テスト(例)'), value: (f) => (f.tests || []).join(' '), render: (f) => examplesOf(f, 'test', 't'), cls: 'mid' },
              { key: 'count', label: t('Count', '回数'), num: true, value: (f) => f.count },
            ],
            rows: news,
            detail: callsOf,
            search: (f) => JSON.stringify(f),
            filters: [{ label: t('Kind', '種類'), value: (f) => f.kind || '' }],
            sort: { key: 'number', dir: 1 },
          })
        : h('div', { class: 'tablewrap' }, h('div', { class: 'empty' }, t('None: the snapshot explains every operation', 'ありません: スナップショットがすべての操作を説明しています'))),
      h('h2', {}, t(`Unused entries (${notSeen.length}): reported only`, `使われなかった項目(${notSeen.length} 件): 報告のみ`)),
      notSeen.length
        ? table({
            columns: [
              numCol,
              { key: 'site', label: t('Site', '場所'), value: (f) => f.site || '', render: (f) => h('span', { class: 'mono' }, f.site) },
              { key: 'kind', label: t('Kind', '種類'), value: (f) => f.kind || '' },
              { key: 'via', label: t('Via', '経由'), value: (f) => f.pkg || '' },
              { key: 'entry', label: t('Target', '対象'), value: (f) => f.entry.target, render: (f) => h('span', { class: 'mono' }, f.entry.target), cls: 'wide' },
              { key: 'reason', label: t('Reason', '理由'), value: (f) => f.entry.reason || '' },
            ],
            rows: notSeen,
            sort: { key: 'number', dir: 1 },
          })
        : h('div', { class: 'tablewrap' }, h('div', { class: 'empty' }, t('None', 'ありません'))),
    );
    return { el };
  }

  // ---------------------------------------------------------------- the snapshot
  function buildSnapshot() {
    const el = h(
      'section',
      {},
      h(
        'p',
        { class: 'lead' },
        t(
          'Every entry of pawtrail.snap: one kind of operation, on one target pattern, made by one function of the tool (through a package or a program when "via" says so), with how many operations of this run it explained.',
          'pawtrail.snap のすべての項目です。項目は、ツールの 1 つの関数がする(「経由」があればそのパッケージかプログラムを通して)、1 種類の操作の、1 つの対象のパターンです。この実行の操作をいくつ説明したかを付けています。',
        ),
      ),
      D.entries.length
        ? table({
            columns: [
              { key: 'site', label: t('Site', '場所'), value: (e) => e.site, render: (e) => h('span', { class: 'mono' }, e.site) },
              { key: 'kind', label: t('Kind', '種類'), value: (e) => e.kind },
              { key: 'via', label: t('Via', '経由'), value: (e) => e.via || '' },
              { key: 'target', label: t('Target', '対象'), value: (e) => e.target, render: (e) => h('span', { class: 'mono' }, e.target), cls: 'wide' },
              { key: 'reason', label: t('Reason', '理由'), value: (e) => e.reason || '' },
              { key: 'count', label: t('Seen', '回数'), num: true, value: (e) => e.count },
            ],
            rows: D.entries,
            search: (e) => [e.site, e.kind, e.via, e.target, e.reason].join(' '),
            filters: [{ label: t('Kind', '種類'), value: (e) => e.kind }],
            sort: { key: 'site', dir: 1 },
          })
        : h('div', { class: 'tablewrap' }, h('div', { class: 'empty' }, t('No snapshot yet: pawtrail accept --all makes the first one', 'スナップショットはまだありません: pawtrail accept --all で最初のものができます'))),
    );
    return { el };
  }

  // ---------------------------------------------------------------- how far to trust the run, and what it was made from
  function buildTrust() {
    const M = D.manifest;
    const kv = (rows) =>
      h('div', { class: 'tablewrap' }, h('table', {}, h('tbody', {}, rows.map(([k, v]) => h('tr', {}, h('th', { class: 'static' }, k), h('td', {}, v))))));
    const hashes = (title, obj) => {
      const rows = Object.entries(obj || {});
      return h('details', {}, h('summary', {}, `${title} (${rows.length})`), kv(rows.map(([k, v]) => [h('span', { class: 'mono' }, k), h('span', { class: 'mono' }, v)])));
    };
    const el = h(
      'section',
      {},
      h(
        'p',
        { class: 'lead' },
        t(
          'How far to trust this run, and what its result was made from, by SHA-256. manifest.json holds the same: `pawtrail verify --manifest` checks records against it without running anything, `pawtrail run --manifest` runs the tests again and compares the result.',
          'この実行をどこまで信じてよいかと、結果が何から作られたか(SHA-256)です。manifest.json に同じものがあります。`pawtrail verify --manifest` は何も走らせずに記録を突き合わせ、`pawtrail run --manifest` はテストを走らせ直して結果を比べます。',
        ),
      ),
      D.trust.length ? kv(D.trust) : h('div', { class: 'tablewrap' }, h('div', { class: 'empty' }, t('No manifest', 'manifest はありません'))),
      M
        ? h(
            'div',
            {},
            h('h2', {}, t('Hashes', 'ハッシュ')),
            kv([
              [t('Result', '結果'), h('span', { class: 'mono' }, M.result.digest)],
              [t('Records', '記録'), h('span', { class: 'mono' }, M.records.digest)],
              [t('Inputs', '入力'), h('span', { class: 'mono' }, M.inputs.digest)],
              ['pawtrail', h('span', { class: 'mono' }, `${M.pawtrail.version} ${M.pawtrail.commit || ''} ${M.pawtrail.sha256 || ''}`)],
            ]),
            hashes(t('Inputs', '入力'), M.inputs.files),
            hashes(t('Records', '記録'), M.records.files),
            M.run ? hashes(t('Programs the tests ran', 'テストが起動したプログラム'), Object.fromEntries(M.run.programs.map((p) => [`${p.path} (${p.runs})`, p.sha256 || '?']))) : '',
            hashes(t('What the result digest is made of', '結果のダイジェストの中身'), Object.fromEntries(M.result.lines.map((l, i) => [String(i + 1), l]))),
          )
        : '',
    );
    return { el };
  }

  // ---------------------------------------------------------------- other verdicts
  function buildSummary() {
    const failCols = [
      { key: 'rule', label: t('Verdict', '判定'), value: (f) => T.rule[f.rule], render: (f) => h('span', { class: 'badge b-bad' }, T.rule[f.rule] + (f.detail ? t(` (${f.detail})`, `(${f.detail})`) : '')) },
      { key: 'kind', label: t('Kind', '種類'), value: (f) => f.kind || '' },
      { key: 'op', label: t('Operation', '操作'), value: (f) => f.op || '' },
      { key: 'target', label: t('Target (examples)', '宛先(例)'), value: (f) => (f.targets || []).join(' '), render: (f) => examplesOf(f, 'target'), cls: 'wide' },
      { key: 'site', label: t('Origin', '発生箇所'), value: (f) => f.site || f.origin || '', render: siteOf },
      { key: 'pkg', label: t('Via', '経由'), value: (f) => f.pkg || '' },
      { key: 'process', label: t('Process', 'プロセス'), value: (f) => f.process || '', render: (f) => h('span', { class: 'mono' }, f.process || '') },
      { key: 'tests', label: t('Test (examples)', 'テスト(例)'), value: (f) => (f.tests || []).join(' '), render: (f) => examplesOf(f, 'test', 't'), cls: 'mid' },
      { key: 'count', label: t('Count', '回数'), num: true, value: (f) => f.count },
    ];
    const el = h(
      'section',
      {},
      h(
        'p',
        { class: 'lead' },
        t(
          'Any failure makes the exit code 1 (new operations are under "Differences"). "Observed operations" has every operation, the allowed ones included.',
          '失敗があると終了コード 1 になります(新しい操作は「違い」にあります)。「観測された外部操作」には、許可されたものも含めて全部の操作があります。',
        ),
      ),
      h('h2', {}, t(`Failures (${otherFails.length})`, `失敗(${otherFails.length} 件)`)),
      otherFails.length
        ? table({ columns: failCols, rows: otherFails, detail: callsOf, search: (f) => JSON.stringify(f), filters: [{ label: t('Verdict', '判定'), value: (f) => T.rule[f.rule] }], sort: { key: 'rule', dir: 1 } })
        : h('div', { class: 'tablewrap' }, h('div', { class: 'empty' }, t('No failures', '失敗はありません'))),
      h('h2', {}, t(`Untested external operation calls (${reports.length}): reported only`, `テストされていない外部操作の呼び出し(${reports.length} 件): 報告のみ`)),
      h('p', { class: 'lead' }, t('Calls in the code that may make an external operation, which no test made and no entry of the snapshot covers. Add a test that makes the operation (or remove the code if nothing uses it).', 'コードにある外部操作の呼び出しのうち、テストで一度も起きず、スナップショットのどの項目にも無いものです。その操作を起こすテストを足してください(使われていないコードなら消します)。')),
      reports.length
        ? table({
            columns: [
              { key: 'site', label: t('Site', '場所'), value: (f) => f.site, render: siteOf },
              { key: 'kind', label: t('Kind', '種類'), value: (f) => f.kind },
              { key: 'detail', label: 'API', value: (f) => f.detail || '', render: (f) => h('span', { class: 'mono' }, f.detail || '') },
              { key: 'rule', label: t('State', '状態'), value: (f) => T.rule[f.rule] },
            ],
            rows: reports,
            sort: { key: 'site', dir: 1 },
          })
        : h('div', { class: 'tablewrap' }, h('div', { class: 'empty' }, t('None', 'ありません'))),
    );
    return { el };
  }

  // ---------------------------------------------------------------- observed operations
  const STARTED_BY = t('started by ', '起動元 ');
  const FAILED = t('failure', '失敗');
  const ALLOWED = t('allowed', '許可');
  const AREA_TESTS = t('test code', 'テストコード');
  const AREA_TOOL = t('the tool', 'ツール本体');
  function basisGroup(c) {
    if (c.rule) return FAILED;
    if (c.basis === 'pawtrail.snap') return 'pawtrail.snap';
    if (c.basis.startsWith('allow.')) return c.basis;
    if (c.basis === 'ignore') return 'ignore';
    return t('other (follow-ups, inside fetch, ...)', 'その他(後続・fetch の中など)');
  }
  function buildOps() {
    const rows = D.captures.map((c) => ({ ...c, area: c.basis === 'allow.tests' ? AREA_TESTS : AREA_TOOL }));
    // (basisText is basis in the page's language)
    const basisCell = (c) => (c.rule ? '' : h('span', { class: 'mono' }, c.basisText));
    const el = h(
      'section',
      {},
      h(
        'p',
        { class: 'lead' },
        t(
          'Every external operation recorded while the tests ran (file writes, connections, started processes, Workers, native addons). Operations of the same kind from the same place share a row, with up to 3 examples of targets and test names. Click a row or ▸ (with the keyboard: Tab and Enter) to show all its calls, counted by target, test and arguments. "Reason" is what allowed the operation (pawtrail.snap: an entry of the snapshot); "strace" is how many of the JS calls strace also saw the syscall of.',
          'テストの実行中に記録したすべての外部操作(ファイルの書き込み・通信・プロセスの起動・Worker・ネイティブアドオン)です。同じ場所・同じ種類のものは1行にまとめ、宛先とテスト名は例を最大 3 つ出します。行か ▸ を押す(キーボードでは Tab と Enter)と、呼び出しを全件(宛先・テスト・引数ごとに回数付き)表示します。「根拠」はその操作を通したもの(pawtrail.snap はスナップショットの項目)、「strace」は JS の呼び出しの裏の syscall を strace でも確認できた数です。',
        ),
      ),
      table({
        columns: [
          {
            key: 'ok',
            label: t('Verdict', '可否'),
            cls: 'nw',
            value: (c) => (c.rule ? 0 : 1),
            render: (c) => (c.rule ? h('span', { class: 'badge b-bad' }, `${FAILED}: ${T.rule[c.rule]}`) : h('span', { class: 'badge b-ok' }, ALLOWED)),
          },
          { key: 'area', label: t('Part', '区分'), value: (c) => c.area, cls: 'nw' },
          { key: 'basis', label: t('Reason', '根拠'), value: (c) => c.basisText, render: basisCell },
          { key: 'source', label: t('Record', '記録'), value: (c) => (c.source === 'js' ? 'JS' : 'strace') },
          { key: 'kind', label: t('Kind', '種類'), value: (c) => c.kind },
          { key: 'ops', label: t('Operation', '操作'), value: (c) => c.ops.join(', '), render: (c) => h('span', { class: 'mono' }, c.ops.join(', ')) },
          { key: 'targets', label: t('Target (examples)', '宛先(例)'), value: (c) => c.targets.join(' '), render: (c) => examplesOf(c, 'target'), cls: 'wide' },
          { key: 'site', label: t('Origin', '発生箇所'), value: (c) => c.site || c.origin || '', render: siteOf },
          { key: 'pkg', label: t('Via', '経由'), value: (c) => c.pkg || '' },
          { key: 'process', label: t('Process', 'プロセス'), value: (c) => c.process || '', render: (c) => h('span', { class: 'mono' }, c.process || '') },
          { key: 'tests', label: t('Test (examples)', 'テスト(例)'), value: (c) => c.tests.join(' '), render: (c) => examplesOf(c, 'test', 't'), cls: 'mid' },
          { key: 'count', label: t('Count', '回数'), num: true, value: (c) => c.count },
          { key: 'confirmed', label: 'strace', num: true, value: (c) => (c.source === 'js' ? c.confirmed : -1), render: (c) => (c.source === 'js' ? c.confirmed : '') },
        ],
        rows,
        detail: callsOf,
        search: (c) => [c.basisText, c.kind, c.ops.join(' '), c.targets.join(' '), c.site, c.origin, c.pkg, c.process, c.tests.join(' '), callsText(c)].join(' '),
        filters: [
          { label: t('Verdict', '可否'), value: (c) => (c.rule ? FAILED : ALLOWED) },
          { label: t('Part', '区分'), value: (c) => c.area },
          { label: t('Kind', '種類'), value: (c) => c.kind },
          { label: t('Record', '記録'), value: (c) => (c.source === 'js' ? 'JS' : 'strace') },
          { label: t('Reason', '根拠'), value: basisGroup },
        ],
        toggles: [{ label: t('Hide the test code', 'テストコードを隠す'), on: true, test: (c) => c.area !== AREA_TESTS }],
        sort: { key: 'ok', dir: 1 },
      }),
    );
    return { el };
  }

  // ---------------------------------------------------------------- exclusions
  const RISK_LEVELS = [T.risk.high, T.risk.review, T.risk.low];
  function buildExclusions() {
    const el = h(
      'section',
      {},
      h(
        'p',
        { class: 'lead' },
        t(
          'Lines excluded from coverage as not reachable by tests (// coverage: ignore, with a required reason). "Excluded code" is what the lines actually do; "classification" is the result of generic static rules that look only at the shape of the code: high = contains an external operation or a loophole, check = contains a call, a change to outer state, a loop or await, low = only returns a value, only controls flow, only throws, only local variables, or empty. Click a row or → to open the source.',
          'テストで通せないとしてカバレッジから除外した行です(// coverage: ignore、理由は必須)。「除外したコード」がその行で実際にしていること、「分類」はコードの形だけで決めた汎用の静的ルールの結果です: 高 = 外部操作か抜け道を含む、要確認 = 関数呼び出し・外の状態の書き換え・ループ・await を含む、低 = 値を返すだけ・制御だけ・例外を投げるだけ・ローカル変数だけ・空。行か → を押すとソースを開きます。',
        ),
      ),
      table({
        columns: [
          { key: 'risk', label: t('Classification', '分類'), value: (g) => RISK_ORDER[g.risk?.level ?? 'review'], render: (g) => riskBadge(g.risk) },
          { key: 'site', label: t('Location', '場所'), value: (g) => `${g.file}:${String(g.line).padStart(6, '0')}`, render: (g) => siteLink(`${g.file}:${g.line}`) },
          { key: 'lines', label: t('Lines', '行数'), num: true, value: (g) => g.lines.length },
          { key: 'code', label: t('Excluded code', '除外したコード'), value: (g) => g.code, render: (g) => h('pre', {}, dedent(g.code)), sortable: false, cls: 'wide' },
          { key: 'reason', label: t('Reason for the exclusion', '除外の理由'), value: (g) => g.reason, cls: 'mid' },
          { key: 'rrule', label: t('Reason for the classification', '分類の理由'), value: (g) => (g.risk ? T.classRule[g.risk.rule] || g.risk.rule : '') },
        ],
        rows: exclusions,
        search: (g) => `${g.file} ${g.reason} ${g.code}`,
        filters: [
          { label: t('Classification', '分類'), value: (g) => (g.risk ? T.risk[g.risk.level] : ''), order: (v) => RISK_LEVELS.indexOf(v), always: true },
          { label: t('File', 'ファイル'), value: (g) => g.file },
          { label: t('Reason for the classification', '分類の理由'), value: (g) => (g.risk ? T.classRule[g.risk.rule] || g.risk.rule : '') },
        ],
        sort: { key: 'risk', dir: 1 },
        onRow: (g) => (location.hash = `#cov:${g.file}:${g.line}`),
        empty: t('No exclusions', '除外はありません'),
      }),
    );
    return { el };
  }
  function dedent(code) {
    const lines = code.split('\n');
    const ind = Math.min(...lines.filter((l) => l.trim()).map((l) => /^\s*/.exec(l)[0].length));
    return lines.map((l) => l.slice(Number.isFinite(ind) ? ind : 0)).join('\n');
  }

  // ---------------------------------------------------------------- coverage
  function buildCoverage() {
    const panel = h('div', { class: 'srcpanel' });
    let current;
    let focusOnly = false;
    const bar = (c, n) => h('span', {}, h('span', { class: 'bar' }, h('i', { style: `width:${n ? (c / n) * 100 : 0}%` })), pct(c, n));
    const fileTable = table({
      columns: [
        { key: 'file', label: t('File', 'ファイル'), value: (f) => f.file, render: (f) => h('span', { class: 'mono' }, f.file) },
        { key: 'lines', label: t('Lines', '行'), num: true, value: (f) => (f.lines ? f.covered / f.lines : 1), render: (f) => (f.notLoaded ? t('not loaded', '読み込まれていない') : bar(f.covered, f.lines)) },
        { key: 'fn', label: t('Functions', '関数'), num: true, value: (f) => (f.functions.total ? f.functions.covered / f.functions.total : 1), render: (f) => pct(f.functions.covered, f.functions.total) },
        { key: 'br', label: t('Branches', '分岐'), num: true, value: (f) => (f.branches.total ? f.branches.covered / f.branches.total : 1), render: (f) => pct(f.branches.covered, f.branches.total) },
        { key: 'excl', label: t('Excluded', '除外'), num: true, value: (f) => f.ignored.length },
        { key: 'sinks', label: t('sinks', '外部操作'), num: true, value: (f) => f.sinks.length },
      ],
      rows: D.files,
      search: (f) => f.file,
      sort: { key: 'file', dir: 1 },
      onRow: (f) => (location.hash = `#cov:${f.file}`),
    });
    const missedSection = h(
      'div',
      {},
      h('h2', {}, t(`Code that never ran (${missed.length})`, `通らなかった処理(${missed.length} 件)`)),
      missed.length
        ? table({
            columns: [
              { key: 'risk', label: t('Classification', '分類'), value: (m) => RISK_ORDER[m.risk?.level ?? 'review'], render: (m) => riskBadge(m.risk) },
              { key: 'site', label: t('Location', '場所'), value: (m) => `${m.file}:${String(m.line).padStart(6, '0')}`, render: (m) => siteLink(`${m.file}:${m.line}:${m.col}`) },
              { key: 'kind', label: t('Kind', '種類'), value: (m) => (m.kind === 'function' ? `${FUNCTION}${m.name ? ' ' + m.name : ''}` : BRANCH) },
              { key: 'code', label: t('Code', 'コード'), value: (m) => m.code, render: (m) => h('pre', {}, m.code) },
              { key: 'rrule', label: t('Reason for the classification', '分類の理由'), value: (m) => (m.risk ? T.classRule[m.risk.rule] || m.risk.rule : '') },
            ],
            rows: missed,
            search: (m) => `${m.file} ${m.code}`,
            filters: [
              { label: t('Classification', '分類'), value: (m) => (m.risk ? T.risk[m.risk.level] : ''), order: (v) => RISK_LEVELS.indexOf(v) },
              { label: t('Kind', '種類'), value: (m) => (m.kind === 'function' ? FUNCTION : BRANCH) },
              { label: t('File', 'ファイル'), value: (m) => m.file },
            ],
            sort: { key: 'risk', dir: 1 },
            onRow: (m) => (location.hash = `#cov:${m.file}:${m.line}`),
          })
        : h('div', { class: 'tablewrap' }, h('div', { class: 'empty' }, t('None: every function was called and every branch taken (the exclusions aside)', 'ありません: すべての関数が呼ばれ、すべての分岐を通りました(除外したものを除く)'))),
    );
    const el = h(
      'section',
      {},
      h(
        'p',
        { class: 'lead' },
        t(
          'The coverage of every process the tests ran (child processes and Workers included), merged. Choose a file to see each line as reached / not reached / excluded, with the external operations and the code that never ran over it.',
          'テストを走らせたすべてのプロセス(子プロセス・Worker を含む)のカバレッジを合わせたものです。ファイルを選ぶと、行ごとに 通った / 通らなかった / 除外 と、外部操作の箇所・通らなかった処理を重ねて表示します。',
        ),
      ),
      missedSection,
      h('h2', {}, t('Files', 'ファイル')),
      h('div', { class: 'covlayout' }, fileTable, panel),
    );

    function renderFile(f, target) {
      current = f;
      const lines = f.source.split('\n');
      if (lines[lines.length - 1] === '') lines.pop();
      const exec = new Set(f.executable);
      const miss = new Set(f.uncovered);
      const excl = new Map();
      for (const g of f.ignored) for (const n of g.lines) excl.set(n, g);
      const exclStart = new Map(f.ignored.map((g) => [g.line, g]));
      const notes = new Map();
      const note = (n, cls, ...kids) => (notes.get(n) || notes.set(n, []).get(n)).push(h('div', { class: `note ${cls}` }, h('div'), h('div', {}, ...kids)));
      for (const g of f.ignored) note(
          g.line,
          'excl',
          riskBadge(g.risk),
          t(` excluded, ${g.lines.length} lines: ${g.reason}`, ` 除外 ${g.lines.length} 行: ${g.reason}`),
          g.risk ? t(` (classified by: ${T.classRule[g.risk.rule] || g.risk.rule})`, `(分類の理由: ${T.classRule[g.risk.rule] || g.risk.rule})`) : '',
        );
      for (const m of f.missed) note(m.line, 'missed', riskBadge(m.risk), t(` ${m.kind === 'function' ? 'function' : 'branch'} not reached (${m.line}:${m.col})`, ` 通らなかった${m.kind === 'function' ? '関数' : '分岐'}(${m.line}:${m.col})`));
      for (const k of f.sinks) note(k.line, 'sink', t(`external operation: ${k.api} (${k.kind})`, `外部操作: ${k.api}(${k.kind})`));
      const interesting = new Set();
      const mark = (n) => {
        for (let i = n - 2; i <= n + 2; i++) interesting.add(i);
      };
      for (const n of miss) mark(n);
      for (const n of excl.keys()) mark(n);
      for (const n of notes.keys()) mark(n);
      if (target) mark(target);
      const src = h('div', { class: 'src' });
      let skipped = 0;
      lines.forEach((text, i) => {
        const n = i + 1;
        if (focusOnly && !interesting.has(n)) {
          skipped++;
          return;
        }
        if (skipped) {
          src.append(h('div', { class: 'gap' }, t(`… ${skipped} lines …`, `… ${skipped} 行 …`)));
          skipped = 0;
        }
        const cls = excl.has(n) ? 'excl' : miss.has(n) ? 'miss' : exec.has(n) ? 'hit' : '';
        const g = excl.get(n) || exclStart.get(n);
        src.append(
          h(
            'div',
            { class: `ln ${cls}`, id: `L${n}`, title: g ? t(`excluded: ${g.reason}`, `除外: ${g.reason}`) : undefined },
            h('span', { class: 'no' }, n),
            h('span', { class: 'mark' }),
            h('span', { class: 'code' }, text || ' '),
          ),
        );
        for (const nt of notes.get(n) || []) src.append(nt);
      });
      if (skipped) src.append(h('div', { class: 'gap' }, t(`… ${skipped} lines …`, `… ${skipped} 行 …`)));
      const check = h('input', {
        type: 'checkbox',
        checked: focusOnly,
        onchange: (e) => {
          focusOnly = e.target.checked;
          renderFile(current, target);
        },
      });
      panel.replaceChildren(
        h(
          'div',
          { class: 'srchead' },
          h('span', { class: 'name' }, f.file),
          h(
            'span',
            { class: 'muted' },
            t(
              `lines ${pct(f.covered, f.lines)} · functions ${pct(f.functions.covered, f.functions.total)} · branches ${pct(f.branches.covered, f.branches.total)}`,
              `行 ${pct(f.covered, f.lines)} ・ 関数 ${pct(f.functions.covered, f.functions.total)} ・ 分岐 ${pct(f.branches.covered, f.branches.total)}`,
            ),
          ),
          h(
            'div',
            { class: 'legend' },
            h('span', { class: 'l-hit' }, t('reached', '通った')),
            h('span', { class: 'l-miss' }, t('not reached', '通らなかった')),
            h('span', { class: 'l-excl' }, t('excluded', '除外')),
            h('span', { class: 'l-sink' }, t('external operation', '外部操作')),
          ),
          h('label', { class: 'legend' }, check, t('Only what matters', '要点だけ表示')),
        ),
        src,
      );
      fileTable.querySelectorAll('tbody tr').forEach((tr) => tr.classList.toggle('sel', tr.firstChild?.textContent === f.file));
      if (target) {
        const ln = src.querySelector(`#L${target}`);
        if (ln) {
          ln.classList.add('target');
          requestAnimationFrame(() => (src.scrollTop = ln.offsetTop - src.clientHeight / 3));
        }
      } else src.scrollTop = 0;
    }
    function go(arg) {
      const m = /^(.*?)(?::(\d+))?$/.exec(arg || '');
      const f = files.get(m && m[1]) || current || D.files.slice().sort((a, b) => b.ignored.length - a.ignored.length)[0];
      if (f) renderFile(f, m && m[2] ? Number(m[2]) : undefined);
      else panel.replaceChildren(h('div', { class: 'empty' }, t('No coverage (run measures it)', 'カバレッジはありません(run で測ります)')));
    }
    return { el, go };
  }

  route();
})();
