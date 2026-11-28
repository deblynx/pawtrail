// The page script of report.html (no dependencies). Builds everything from the embedded JSON with textContent only: the data
// holds paths, test names and source code written by others.
(() => {
  'use strict';
  const D = JSON.parse(document.getElementById('data').textContent);
  const T = D.text;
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

  // ---------------------------------------------------------------- sortable, filterable table
  /** detail(row): what a click on the row opens below it (null: nothing to open) */
  function table({ columns, rows, filters = [], search, sort, onRow, detail, empty = '該当なし', toggles = [] }) {
    const state = { q: '', f: filters.map(() => ''), t: toggles.map((t) => !!t.on), key: sort?.key, dir: sort?.dir || 1 };
    const open = new Set();
    const count = h('span', { class: 'count' });
    const bar = h('div', { class: 'filters' });
    if (search) {
      bar.append(
        h('input', {
          type: 'search',
          placeholder: '絞り込み(場所・宛先・テスト名など)',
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
            h('option', { value: '' }, 'すべて'),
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
            title: '並べ替え',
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
      count.textContent = `${list.length} / ${rows.length} 件`;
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
          ? h('button', { type: 'button', class: 'toggle', 'aria-expanded': isOpen ? 'true' : 'false', 'aria-label': isOpen ? '呼び出しを閉じる' : '呼び出しを全件表示', onclick: (e) => (e.stopPropagation(), click()) }, isOpen ? '▾' : '▸')
          : onRow
            ? h('button', { type: 'button', class: 'toggle', 'aria-label': '該当箇所を開く', onclick: (e) => (e.stopPropagation(), click()) }, '→')
            : null;
        if (control && focusRow === r) focusTarget = control;
        const cells = columns.map((c, i) => h('td', { class: c.num ? 'num' : c.cls }, i === 0 && control ? control : '', c.render ? c.render(r) : (c.value(r) ?? '')));
        const tr = h(
          'tr',
          { class: click ? `click${isOpen ? ' open' : ''}` : undefined, title: d ? 'クリックで呼び出しを全件表示' : undefined, onclick: click ? (e) => !e.target.closest('a, button') && click() : undefined },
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
  const more = (shown, total) => (total > shown ? h('span', { class: 'more' }, `ほか ${total - shown} 件`) : '');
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
      h('div', { class: 'k' }, `呼び出し ${r.calls.length} 種類(全 ${total} 回。宛先・テスト・引数ごと)`, r.callsOmitted ? `。ほか ${r.callsOmitted} 回は ${r.calls.length} 種類を超えたので省略` : ''),
      h(
        'table',
        {},
        h('thead', {}, h('tr', {}, h('th', {}, '宛先'), h('th', {}, 'テスト'), h('th', {}, '引数'), h('th', { class: 'num' }, '回数'))),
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
  const reports = D.findings.filter((f) => !f.fail);
  const exclusions = D.files.flatMap((f) => f.ignored.map((g) => ({ ...g, file: f.file })));
  const missed = D.files.flatMap((f) => f.missed.map((m) => ({ ...m, file: f.file })));
  const card = (k, v, sub, cls) => h('div', { class: `card ${cls || ''}` }, h('div', { class: 'k' }, k), h('div', { class: 'v' }, v, sub ? h('small', {}, sub) : ''));
  app.append(
    h(
      'header',
      {},
      h('h1', {}, `pawtrail: ${D.tool}`),
      h('div', { class: 'sub' }, `生成 ${new Date(D.generatedAt).toLocaleString('ja-JP')} ・ 記録 JS フック ${S.hookEvents} 件 / strace ${S.straceEvents} 件 ・ プロセス ${S.processes}(JS フックあり ${S.hookedProcesses})`),
      S.cutStacks
        ? h('div', { class: 'sub warn' }, `strace がスタックを途中までしか辿れず、発生箇所を決められなかった操作 ${S.cutStacks} 件(JS フックの無いプロセスの操作として判定。Rust なら -C force-frame-pointers=yes でビルドすると辿れる)`)
        : '',
    ),
    h(
      'div',
      { class: 'cards' },
      card('判定', fails.length ? `失敗 ${fails.length}` : '失敗なし', '', fails.length ? 'bad' : 'ok'),
      card('観測した外部操作', D.captures.reduce((n, c) => n + c.count, 0), `${D.captures.length} 行`),
      S.lines ? card('行', pct(S.lines.covered, S.lines.total), `${S.lines.covered} / ${S.lines.total}`) : '',
      S.functions ? card('関数', pct(S.functions.covered, S.functions.total), `${S.functions.covered} / ${S.functions.total}`) : '',
      S.branches ? card('分岐', pct(S.branches.covered, S.branches.total), `${S.branches.covered} / ${S.branches.total}`) : '',
      card('除外', exclusions.length, `高 ${exclusions.filter((g) => g.risk?.level === 'high').length} ・ 要確認 ${exclusions.filter((g) => g.risk?.level === 'review').length}`),
      card('注釈', `${S.covered} / ${S.annotations}`, 'テストで通った'),
    ),
  );

  // ---------------------------------------------------------------- tabs
  const tabs = [
    { id: 'summary', label: '判定', n: fails.length, bad: fails.length > 0, build: buildSummary },
    { id: 'ops', label: '観測された外部操作', n: D.captures.length, build: buildOps },
    { id: 'excl', label: '除外', n: exclusions.length, build: buildExclusions },
    { id: 'cov', label: 'カバレッジ', n: missed.length || undefined, bad: missed.length > 0, build: buildCoverage },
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
    show(id || 'summary', rest.join(':'));
  }
  window.addEventListener('hashchange', route);

  // ---------------------------------------------------------------- 判定
  function buildSummary() {
    const failCols = [
      { key: 'rule', label: '判定', value: (f) => T.rule[f.rule], render: (f) => h('span', { class: 'badge b-bad' }, T.rule[f.rule] + (f.detail ? `(${f.detail})` : '')) },
      { key: 'kind', label: '種類', value: (f) => f.kind || '' },
      { key: 'op', label: '操作', value: (f) => f.op || '' },
      { key: 'target', label: '宛先(例)', value: (f) => (f.targets || []).join(' '), render: (f) => examplesOf(f, 'target'), cls: 'wide' },
      { key: 'site', label: '発生箇所', value: (f) => f.site || f.origin || '', render: (f) => (f.site ? siteLink(f.site) : siteLink(f.origin, '起動元 ')) },
      { key: 'pkg', label: 'パッケージ', value: (f) => f.pkg || '' },
      { key: 'process', label: 'プロセス', value: (f) => f.process || '', render: (f) => h('span', { class: 'mono' }, f.process || '') },
      { key: 'tests', label: 'テスト(例)', value: (f) => (f.tests || []).join(' '), render: (f) => examplesOf(f, 'test', 't'), cls: 'mid' },
      { key: 'count', label: '回数', num: true, value: (f) => f.count },
    ];
    const el = h(
      'section',
      {},
      h('p', { class: 'lead' }, '失敗があると終了コード 1 になります。下の「観測された外部操作」には、許可されたものも含めて全部の操作があります。'),
      h('h2', {}, `失敗(${fails.length} 件)`),
      fails.length
        ? table({ columns: failCols, rows: fails, detail: callsOf, search: (f) => JSON.stringify(f), filters: [{ label: '判定', value: (f) => T.rule[f.rule] }], sort: { key: 'rule', dir: 1 } })
        : h('div', { class: 'tablewrap' }, h('div', { class: 'empty' }, '失敗はありません')),
      h('h2', {}, `記録で確かめられなかった注釈(${reports.length} 件)`),
      reports.length
        ? table({
            columns: [
              { key: 'site', label: '注釈', value: (f) => f.site, render: (f) => siteLink(f.site) },
              { key: 'kind', label: '種類', value: (f) => f.kind },
              { key: 'detail', label: 'パターン', value: (f) => f.detail || '', render: (f) => h('span', { class: 'mono' }, f.detail || '') },
              { key: 'rule', label: '状態', value: (f) => T.rule[f.rule] },
            ],
            rows: reports,
            sort: { key: 'site', dir: 1 },
          })
        : h('div', { class: 'tablewrap' }, h('div', { class: 'empty' }, 'ありません')),
    );
    return { el };
  }

  // ---------------------------------------------------------------- 観測された外部操作
  function basisGroup(c) {
    if (c.rule) return '失敗';
    if (c.basis.startsWith('注釈')) return '注釈';
    if (c.basis.startsWith('allow.dependencies')) return 'allow.dependencies';
    if (c.basis.startsWith('allow.')) return c.basis.replace(/[((].*$/, '');
    if (c.basis === 'ignore') return 'ignore';
    return 'その他(後続・fetch の中など)';
  }
  function buildOps() {
    const rows = D.captures.map((c) => ({ ...c, area: c.basis === 'allow.tests' ? 'テストコード' : 'ツール本体' }));
    const basisCell = (c) => {
      if (c.rule) return '';
      const m = /注釈 (\S+:\d+)/.exec(c.basis);
      if (!m) return h('span', { class: 'mono' }, c.basis);
      const [before, after] = c.basis.split(`注釈 ${m[1]}`);
      return h('span', {}, before ? h('span', { class: 'mono' }, before) : '', '注釈 ', siteLink(m[1]), after ? h('span', { class: 'mono' }, after) : '');
    };
    const el = h(
      'section',
      {},
      h(
        'p',
        { class: 'lead' },
        'テストの実行中に記録したすべての外部操作(ファイルの書き込み・通信・プロセスの起動・Worker・ネイティブアドオン)です。同じ場所・同じ種類のものは1行にまとめ、宛先とテスト名は例を最大 3 つ出します。行か ▸ を押す(キーボードでは Tab と Enter)と、呼び出しを全件(宛先・テスト・引数ごとに回数付き)表示します。「根拠」はその操作を通した注釈か設定、「strace」は JS の呼び出しの裏の syscall を strace でも確認できた数です。',
      ),
      table({
        columns: [
          { key: 'ok', label: '可否', cls: 'nw', value: (c) => (c.rule ? 0 : 1), render: (c) => (c.rule ? h('span', { class: 'badge b-bad' }, `失敗: ${T.rule[c.rule]}`) : h('span', { class: 'badge b-ok' }, '許可')) },
          { key: 'area', label: '区分', value: (c) => c.area, cls: 'nw' },
          { key: 'basis', label: '根拠', value: (c) => c.basis, render: basisCell },
          { key: 'source', label: '記録', value: (c) => (c.source === 'js' ? 'JS' : 'strace') },
          { key: 'kind', label: '種類', value: (c) => c.kind },
          { key: 'ops', label: '操作', value: (c) => c.ops.join(', '), render: (c) => h('span', { class: 'mono' }, c.ops.join(', ')) },
          { key: 'targets', label: '宛先(例)', value: (c) => c.targets.join(' '), render: (c) => examplesOf(c, 'target'), cls: 'wide' },
          { key: 'site', label: '発生箇所', value: (c) => c.site || c.origin || '', render: (c) => (c.site ? siteLink(c.site) : siteLink(c.origin, '起動元 ')) },
          { key: 'pkg', label: 'パッケージ', value: (c) => c.pkg || '' },
          { key: 'process', label: 'プロセス', value: (c) => c.process || '', render: (c) => h('span', { class: 'mono' }, c.process || '') },
          { key: 'tests', label: 'テスト(例)', value: (c) => c.tests.join(' '), render: (c) => examplesOf(c, 'test', 't'), cls: 'mid' },
          { key: 'count', label: '回数', num: true, value: (c) => c.count },
          { key: 'confirmed', label: 'strace', num: true, value: (c) => (c.source === 'js' ? c.confirmed : -1), render: (c) => (c.source === 'js' ? c.confirmed : '') },
        ],
        rows,
        detail: callsOf,
        search: (c) => [c.basis, c.kind, c.ops.join(' '), c.targets.join(' '), c.site, c.origin, c.pkg, c.process, c.tests.join(' '), callsText(c)].join(' '),
        filters: [
          { label: '可否', value: (c) => (c.rule ? '失敗' : '許可') },
          { label: '区分', value: (c) => c.area },
          { label: '種類', value: (c) => c.kind },
          { label: '記録', value: (c) => (c.source === 'js' ? 'JS' : 'strace') },
          { label: '根拠', value: basisGroup },
        ],
        toggles: [{ label: 'テストコードを隠す', on: true, test: (c) => c.area !== 'テストコード' }],
        sort: { key: 'ok', dir: 1 },
      }),
    );
    return { el };
  }

  // ---------------------------------------------------------------- 除外
  function buildExclusions() {
    const el = h(
      'section',
      {},
      h(
        'p',
        { class: 'lead' },
        'テストで通せないとしてカバレッジから除外した行です(// coverage: ignore、理由は必須)。「除外したコード」がその行で実際にしていること、「分類」はコードの形だけで決めた汎用の静的ルールの結果です: 高 = 外部操作か抜け道を含む、要確認 = 関数呼び出し・外の状態の書き換え・ループ・await を含む、低 = 値を返すだけ・制御だけ・例外を投げるだけ・ローカル変数だけ・空。行か → を押すとソースを開きます。',
      ),
      table({
        columns: [
          { key: 'risk', label: '分類', value: (g) => RISK_ORDER[g.risk?.level ?? 'review'], render: (g) => riskBadge(g.risk) },
          { key: 'site', label: '場所', value: (g) => `${g.file}:${String(g.line).padStart(6, '0')}`, render: (g) => siteLink(`${g.file}:${g.line}`) },
          { key: 'lines', label: '行数', num: true, value: (g) => g.lines.length },
          { key: 'code', label: '除外したコード', value: (g) => g.code, render: (g) => h('pre', {}, dedent(g.code)), sortable: false, cls: 'wide' },
          { key: 'reason', label: '除外の理由', value: (g) => g.reason, cls: 'mid' },
          { key: 'rrule', label: '分類の理由', value: (g) => (g.risk ? T.classRule[g.risk.rule] || g.risk.rule : '') },
        ],
        rows: exclusions,
        search: (g) => `${g.file} ${g.reason} ${g.code}`,
        filters: [
          { label: '分類', value: (g) => (g.risk ? T.risk[g.risk.level] : ''), order: (v) => ['高', '要確認', '低'].indexOf(v), always: true },
          { label: 'ファイル', value: (g) => g.file },
          { label: '分類の理由', value: (g) => (g.risk ? T.classRule[g.risk.rule] || g.risk.rule : '') },
        ],
        sort: { key: 'risk', dir: 1 },
        onRow: (g) => (location.hash = `#cov:${g.file}:${g.line}`),
        empty: '除外はありません',
      }),
    );
    return { el };
  }
  function dedent(code) {
    const lines = code.split('\n');
    const ind = Math.min(...lines.filter((l) => l.trim()).map((l) => /^\s*/.exec(l)[0].length));
    return lines.map((l) => l.slice(Number.isFinite(ind) ? ind : 0)).join('\n');
  }

  // ---------------------------------------------------------------- カバレッジ
  function buildCoverage() {
    const panel = h('div', { class: 'srcpanel' });
    let current;
    let focusOnly = false;
    const bar = (c, t) => h('span', {}, h('span', { class: 'bar' }, h('i', { style: `width:${t ? (c / t) * 100 : 0}%` })), pct(c, t));
    const fileTable = table({
      columns: [
        { key: 'file', label: 'ファイル', value: (f) => f.file, render: (f) => h('span', { class: 'mono' }, f.file) },
        { key: 'lines', label: '行', num: true, value: (f) => (f.lines ? f.covered / f.lines : 1), render: (f) => (f.notLoaded ? '読み込まれていない' : bar(f.covered, f.lines)) },
        { key: 'fn', label: '関数', num: true, value: (f) => (f.functions.total ? f.functions.covered / f.functions.total : 1), render: (f) => pct(f.functions.covered, f.functions.total) },
        { key: 'br', label: '分岐', num: true, value: (f) => (f.branches.total ? f.branches.covered / f.branches.total : 1), render: (f) => pct(f.branches.covered, f.branches.total) },
        { key: 'excl', label: '除外', num: true, value: (f) => f.ignored.length },
        { key: 'sinks', label: 'sink', num: true, value: (f) => f.sinks.length },
      ],
      rows: D.files,
      search: (f) => f.file,
      sort: { key: 'file', dir: 1 },
      onRow: (f) => (location.hash = `#cov:${f.file}`),
    });
    const missedSection = h(
      'div',
      {},
      h('h2', {}, `通らなかった処理(${missed.length} 件)`),
      missed.length
        ? table({
            columns: [
              { key: 'risk', label: '分類', value: (m) => RISK_ORDER[m.risk?.level ?? 'review'], render: (m) => riskBadge(m.risk) },
              { key: 'site', label: '場所', value: (m) => `${m.file}:${String(m.line).padStart(6, '0')}`, render: (m) => siteLink(`${m.file}:${m.line}:${m.col}`) },
              { key: 'kind', label: '種類', value: (m) => (m.kind === 'function' ? `関数${m.name ? ' ' + m.name : ''}` : '分岐') },
              { key: 'code', label: 'コード', value: (m) => m.code, render: (m) => h('pre', {}, m.code) },
              { key: 'rrule', label: '分類の理由', value: (m) => (m.risk ? T.classRule[m.risk.rule] || m.risk.rule : '') },
            ],
            rows: missed,
            search: (m) => `${m.file} ${m.code}`,
            filters: [
              { label: '分類', value: (m) => (m.risk ? T.risk[m.risk.level] : ''), order: (v) => ['高', '要確認', '低'].indexOf(v) },
              { label: '種類', value: (m) => (m.kind === 'function' ? '関数' : '分岐') },
              { label: 'ファイル', value: (m) => m.file },
            ],
            sort: { key: 'risk', dir: 1 },
            onRow: (m) => (location.hash = `#cov:${m.file}:${m.line}`),
          })
        : h('div', { class: 'tablewrap' }, h('div', { class: 'empty' }, 'ありません: すべての関数が呼ばれ、すべての分岐を通りました(除外したものを除く)')),
    );
    const el = h(
      'section',
      {},
      h('p', { class: 'lead' }, 'テストを走らせたすべてのプロセス(子プロセス・Worker・描画プロセスを含む)のカバレッジを合わせたものです。ファイルを選ぶと、行ごとに 通った / 通らなかった / 除外 と、外部操作の箇所・注釈・通らなかった処理を重ねて表示します。'),
      missedSection,
      h('h2', {}, 'ファイル'),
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
      for (const g of f.ignored) note(g.line, 'excl', riskBadge(g.risk), ` 除外 ${g.lines.length} 行: ${g.reason}`, g.risk ? `(分類の理由: ${T.classRule[g.risk.rule] || g.risk.rule})` : '');
      for (const m of f.missed) note(m.line, 'missed', riskBadge(m.risk), ` 通らなかった${m.kind === 'function' ? '関数' : '分岐'}(${m.line}:${m.col})`);
      for (const k of f.sinks) note(k.line, 'sink', `外部操作: ${k.api}(${k.kind})`);
      for (const a of f.annotations) note(a.line, 'ann', `pawtrail 注釈: ${a.kind} ${a.patterns.join(', ')} — ${a.reason}(${a.start}〜${a.end} 行に効く)`);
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
          src.append(h('div', { class: 'gap' }, `… ${skipped} 行 …`));
          skipped = 0;
        }
        const cls = excl.has(n) ? 'excl' : miss.has(n) ? 'miss' : exec.has(n) ? 'hit' : '';
        const g = excl.get(n) || exclStart.get(n);
        src.append(
          h(
            'div',
            { class: `ln ${cls}`, id: `L${n}`, title: g ? `除外: ${g.reason}` : undefined },
            h('span', { class: 'no' }, n),
            h('span', { class: 'mark' }),
            h('span', { class: 'code' }, text || ' '),
          ),
        );
        for (const nt of notes.get(n) || []) src.append(nt);
      });
      if (skipped) src.append(h('div', { class: 'gap' }, `… ${skipped} 行 …`));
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
          h('span', { class: 'muted' }, `行 ${pct(f.covered, f.lines)} ・ 関数 ${pct(f.functions.covered, f.functions.total)} ・ 分岐 ${pct(f.branches.covered, f.branches.total)}`),
          h('div', { class: 'legend' }, h('span', { class: 'l-hit' }, '通った'), h('span', { class: 'l-miss' }, '通らなかった'), h('span', { class: 'l-excl' }, '除外'), h('span', { class: 'l-sink' }, '外部操作')),
          h('label', { class: 'legend' }, check, '要点だけ表示'),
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
      else panel.replaceChildren(h('div', { class: 'empty' }, 'カバレッジはありません(run で測ります)'));
    }
    return { el, go };
  }

  route();
})();
