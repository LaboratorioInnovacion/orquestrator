// Run with an existing Playwright installation and a freshly built daemon:
// NODE_PATH=/path/to/node_modules node rust-mvp/tests/workspace-browser.cjs /path/to/orquestrator-rust
// Set CHROMIUM_EXECUTABLE if the installed browser is outside Playwright's default location.
const assert = require('node:assert/strict');
const { spawn, execFileSync } = require('node:child_process');
const { once } = require('node:events');
const { mkdtemp, mkdir, rm, writeFile } = require('node:fs/promises');
const { tmpdir } = require('node:os');
const { join, resolve } = require('node:path');
const { createInterface } = require('node:readline');
const { chromium } = require('playwright-core');

async function withDaemon(args, run) {
  const temp = await mkdtemp(join(tmpdir(), 'orquestrator-workspace-'));
  const child = spawn(resolve(process.argv[2] ?? 'rust-mvp/target/debug/orquestrator-rust'),
    [...args, '--no-browser', '--port', '0', '--data', join(temp, 'data')],
    { stdio: ['ignore', 'pipe', 'inherit'] });
  const exited = once(child, 'close');
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  try {
    const base = (await lines.next()).value?.match(/^Panel: (.+)$/)?.[1];
    const token = (await lines.next()).value?.match(/^Token del panel: (.+)$/)?.[1];
    assert.ok(base && token);
    const api = async (path, body) => {
      const response = await fetch(`${base}/api${path}`, {
        method: body ? 'POST' : 'GET',
        headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json' },
        body: body && JSON.stringify(body),
      });
      assert.ok(response.ok, `${path}: ${response.status}`);
      return response.json();
    };
    await run({ base, token, api, temp });
  } finally {
    child.kill();
    await exited;
    await rm(temp, { recursive: true, force: true });
  }
}

async function signIn(page, token) {
  await page.locator('#token').fill(token);
  await page.locator('#login-form button').click();
  await page.locator('#chat-main').waitFor();
}

async function settingsNavigation(page) {
  await page.locator('#show-settings').click();
  await page.locator('#settings-models-heading').waitFor();
  assert.equal(await page.locator('#settings-models-heading:focus').count(), 1);
  await page.locator('[data-settings="session"]').click();
  await page.locator('#settings-session-heading:focus').waitFor();
  await page.locator('#settings-logout').waitFor();
  await page.locator('#settings-models').waitFor({ state: 'hidden' });
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await page.locator('#settings-back').click();
  await page.locator('#chat-main').waitFor();
  assert.equal(await page.locator('#show-settings:focus').count(), 1);
}

async function emptyWorkflow(page, { base, token, api }) {
  await page.goto(base);
  await signIn(page, token);
  await page.locator('#chat-welcome').waitFor();
  assert.equal(await page.locator('#composer-device').textContent(), 'Equipo del motor');
  await page.locator('#composer-folder-unbound').getByText('Sin carpeta').waitFor();
  await page.locator('#tools-launcher').waitFor();
  assert.ok(await page.locator('#compose').evaluate(form => form.getBoundingClientRect().bottom <= innerHeight));
  await settingsNavigation(page);
  await page.setViewportSize({ width: 360, height: 800 });
  await page.locator('#chat-sidebar').waitFor({ state: 'hidden' });
  assert.ok(await page.locator('#compose').evaluate(form => form.getBoundingClientRect().bottom <= innerHeight));
  await page.locator('#prompt').fill('First local message');
  await page.locator('#send').click();
  await page.getByText(/Este es un chat de demostración/).waitFor();
  await page.locator('#chat-welcome').waitFor({ state: 'hidden' });
  const [local] = await api('/sessions');
  assert.equal(local.title, 'First local message');
  assert.equal(local.server_id, undefined);
  assert.equal(local.project_id, undefined);
}

async function demoWorkflow(page, { base, token, api, temp }) {
  const plan = { title: 'Same project name', objective: 'Check workspace identity',
    tasks: [{ key: 'check', role: 'researcher', instruction: 'Check the workspace.' }] };
  const projects = [];
  for (const title of ['Alpha', 'Beta']) {
    const { id } = await api('/projects', plan);
    const source = await api('/sessions', { title: `${title} source`, project_id: id });
    await api(`/sessions/${source.id}/summary`, { project: id, title, content: `${title} context` });
    projects.push({ id, title });
  }

  const seeContext = async ({ id, title }) => {
    const summary = page.locator('#chat-context-label');
    await page.getByText(`Proyecto: Same project name · Resumen cargado: ${title}`, { exact: true }).waitFor();
    assert.match(await summary.getAttribute('title'), new RegExp(id));
    await summary.click();
    assert.equal(await page.locator('#chat-context-content').textContent(), `${title} context`);
  };
  await page.goto(base);
  await signIn(page, token);
  await settingsNavigation(page);
  for (const project of projects) {
    await page.locator('#chat-project-filter').selectOption(project.id);
    await page.locator('#new-chat').click();
    const picker = page.locator('#chat-project');
    await picker.locator(`option[value="${project.id}"]`).waitFor({ state: 'attached' });
    assert.equal(await picker.inputValue(), project.id);
    await page.locator('#title').fill(`${project.title} chat`);
    await page.locator('#new-chat-folder').fill(temp);
    await page.locator('#create-chat').click();
    await seeContext(project);
  }
  await page.locator('#sessions button').filter({ hasText: 'Beta chat' }).waitFor();
  await page.locator('#sessions button').filter({ hasText: 'Alpha chat' }).waitFor({ state: 'hidden' });
  await page.locator('#chat-project-filter').selectOption('all');
  await page.locator('#sessions button').filter({ hasText: 'Alpha chat' }).click();
  await seeContext(projects[0]);
  const summaryEditor = page.locator('#chat-summary > summary');
  await summaryEditor.click();
  const summaryProject = page.locator('#summary-project');
  await summaryProject.waitFor();
  assert.equal(await summaryProject.inputValue(), projects[0].id);
  assert.ok(await summaryProject.isDisabled());
  await summaryEditor.click();
  await page.locator('#prompt').fill('Workspace smoke');
  await page.locator('#send').click();
  await page.getByText(/Este es un chat de demostración/).waitFor();
  await page.reload();
  await signIn(page, token);
  await seeContext(projects[0]);

  await page.setViewportSize({ width: 360, height: 800 });
  const sidebar = page.locator('#chat-sidebar');
  await sidebar.waitFor({ state: 'hidden' });
  await page.locator('#chat-sidebar-toggle').press('Enter');
  await sidebar.waitFor();
  await page.locator('#sessions button').filter({ hasText: 'Beta chat' }).click();
  await sidebar.waitFor({ state: 'hidden' });
  await seeContext(projects[1]);
  await page.locator('#chat-tools-toggle').press('Enter');
  await page.locator('#tool-files').waitFor();
  assert.equal(await page.locator('#chat-tools-toggle').getAttribute('aria-expanded'), 'true');
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await page.locator('#chat-tools-close').click();
  await page.locator('#workbench').waitFor({ state: 'hidden' });
  assert.equal(await page.locator('#chat-tools-toggle').evaluate(node => node === document.activeElement), true);
  await settingsNavigation(page);
  await page.locator('#chat-sidebar-toggle').click();
  await page.locator('#chat-project-filter').selectOption('none');
  await page.locator('#new-chat').click();
  await page.locator('#title').fill('Unlinked chat');
  await page.locator('#new-chat-folder').fill(temp);
  await page.locator('#create-chat').click();
  await page.getByText('Sin contexto de proyecto', { exact: true }).waitFor();
  assert.equal(await page.locator('#chat-context-content').textContent(), '');

  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${base}/desktop`);
  await signIn(page, token);
  await page.locator('body.desktop').waitFor();
  await page.locator('#chat-sidebar-close').click();
  await page.keyboard.press('Control+o');
  await page.locator('#chat-sidebar').waitFor();
  assert.ok(await page.locator('#sessions button:focus').count());
  await settingsNavigation(page);
}

async function sshWorkspaces(page, { base, token, api }) {
  const servers = [];
  for (let index = 0; index < 4; index++) {
    servers.push(await api('/servers', {
      name: 'Build host', host: 'builder.example.test', port: 22, username: 'fixture',
      host_key: 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITestFixtureOnly000000000000000000000000',
    }));
  }
  const matching = [];
  const remoteFolder = '/srv/same workspace';
  for (let index = 0; index < 2; index++) {
    const { id } = await api('/projects', { title: 'Build plan', objective: 'Check workspace identity',
      tasks: [{ key: 'check', role: 'researcher', instruction: 'Check the workspace.' }] });
    const source = await api('/sessions', { title: 'Source', project_id: id });
    await api(`/sessions/${source.id}/summary`, { project: id, title: `Summary ${index}`, content: `Context ${index}` });
    const remote = await api('/sessions', {
      title: 'Same chat title', server_id: servers[index].id, project_id: id, directory: remoteFolder,
    });
    matching.push({ id, remote });
  }
  const local = await api('/sessions', { title: 'Same chat title' });
  const inventory = await api('/servers');
  let testRequests = 0;
  let editorRequests = 0;
  await page.route('**/api/sessions/*/workspace', async route => {
    editorRequests++;
    assert.ok(route.request().url().includes(matching[1].remote.id));
    assert.equal(route.request().postDataJSON().directory, remoteFolder);
    await route.fulfill({ json: { entries:[{name:'authorized-fixture.txt', directory:false}] } });
  });
  await page.route('**/api/servers/*/test', async route => {
    testRequests++;
    await route.abort();
  });
  await page.route('**/api/servers', async route => {
    await route.fulfill({ json: inventory.map(item => item.id === servers[0].id
      ? { ...item, last_test: 'ok', tested_at: new Date(Date.now() - 60_000).toISOString() }
      : item.id === servers[2].id ? { ...item, last_test: 'demo', tested_at: new Date().toISOString() }
        : item.id === servers[3].id ? { ...item, last_test: 'ok', tested_at: '2020-01-01T00:00:00Z' } : item) });
  });
  let sshStates = {};
  await page.route('**/api/terminals/ssh-status', route => route.fulfill({ json: sshStates }));
  await page.goto(`${base}/desktop`);
  await signIn(page, token);
  await page.locator('body.desktop').waitFor();
  const row = index => page.locator(`#ssh-workspaces [data-server-id="${servers[index].id}"]`);
  const chat = id => page.locator(`[data-session="${id}"]`);
  const live = index => row(index).locator('.ssh-live-dot.active');
  await row(0).locator('.ssh-live-dot[aria-label="Sin conexión SSH activa"]').waitFor();
  assert.equal(await page.locator('#ssh-workspaces li.ssh-workspace').count(), 4);
  for (let index = 0; index < 4; index++) assert.equal(await live(index).count(), 0);
  sshStates = { [servers[0].id]: 'pending' };
  await row(0).locator('.ssh-live-dot[aria-label="Conexión SSH pendiente de confirmación"]').waitFor();
  assert.equal(await live(0).count(), 0);
  await row(0).locator('summary').focus();
  sshStates = { [servers[0].id]: 'active', [servers[2].id]: 'active' };
  await live(0).waitFor();
  await live(2).waitFor();
  assert.equal(await row(0).locator('summary:focus').count(), 1);
  assert.equal(await live(1).count(), 0);
  assert.equal(await live(3).count(), 0);
  sshStates = { [servers[2].id]: 'active' };
  await live(0).waitFor({ state: 'hidden' });
  assert.equal(await live(2).count(), 1);
  await page.reload();
  await signIn(page, token);
  await live(2).waitFor();
  sshStates = {};
  await live(2).waitFor({ state: 'hidden' });
  assert.equal(await row(0).locator(`[data-session="${matching[1].remote.id}"]`).count(), 0);
  for (let index = 0; index < 2; index++) {
    assert.equal(await row(index).getByRole('list', { name: remoteFolder }).locator('button').count(), 1);
  }
  assert.equal(await page.locator(`#sessions [data-session="${local.id}"]`).count(), 1);
  assert.equal(await page.locator(`#ssh-workspaces [data-session="${local.id}"]`).count(), 0);
  await row(1).locator('summary').press('Enter');
  await row(1).getByText('Sin prueba de conexión').waitFor();
  await row(0).locator('summary').click();
  await row(0).getByText('1 conversación', { exact: true }).waitFor();
  await row(0).getByText('builder.example.test:22', { exact: true }).waitFor();
  await row(0).getByText(/Última prueba correcta/).waitFor();
  await row(0).getByText('Sin conexión SSH activa', { exact: true }).waitFor();
  assert.doesNotMatch(await row(0).locator('.ssh-inspection').textContent(), /Ruta/);
  await row(1).getByRole('button', { name: 'Abrir servidor' }).click();
  await page.locator(`#server-list [data-server-id="${servers[1].id}"][aria-current="true"]`).waitFor();
  await page.locator('#show-chat').click();

  for (const [index, { id, remote }] of matching.entries()) {
    const button = row(index).locator(`[data-session="${remote.id}"]`);
    await button.click();
    const context = page.locator('#chat-context-label');
    await page.getByText(`Proyecto: Build plan · Resumen cargado: Summary ${index}`, { exact: true }).waitFor();
    assert.match(await context.getAttribute('title'), new RegExp(id));
    assert.equal(await page.locator('#chat-context-content').textContent(), `Context ${index}`);
    const device = page.locator('#composer-device-details');
    const folder = page.locator('#composer-folder-details');
    await device.getByText('Build host', { exact:true }).waitFor();
    await folder.getByText('same workspace', { exact:true }).waitFor();
    await device.locator('summary').press('Enter');
    await device.getByText(`SSH · builder.example.test:22 · ID: ${servers[index].id}`).waitFor();
    await folder.locator('summary').press('Enter');
    await folder.getByText(remoteFolder, { exact:true }).waitFor();
    await folder.locator('summary').press('Enter');
    assert.ok(await page.locator('#composer-scope').evaluate(node => node.nextElementSibling.id === 'compose'));
  }
  await page.locator('#chat-workspace-open').click();
  await page.locator('#workspace-ssh-dialog').waitFor();
  assert.match(await page.locator('#workspace-ssh-target').textContent(), /builder\.example\.test:22/);
  assert.equal(await page.locator('#workspace-ssh-path').inputValue(), remoteFolder);
  assert.equal(await page.locator('#workspace-ssh-path').isEditable(), false);
  await page.locator('#workspace-ssh-cancel').click();
  assert.equal(editorRequests, 0);
  await page.locator('#chat-workspace-open').click();
  await page.locator('#workspace-ssh-form button[type="submit"]').click();
  await page.getByRole('button', { name: 'authorized-fixture.txt' }).waitFor();
  assert.equal(editorRequests, 1);
  await page.locator('#chat-terminal-open').click();
  await page.locator('#tool-terminal').waitFor();
  assert.match(await page.locator('#terminal-help').textContent(), /no admite la carpeta vinculada/);
  assert.equal(await page.locator('#terminal-ssh-dialog').isVisible(), false);
  assert.equal(await page.locator('#terminal-local').isVisible(), false);
  await page.locator('#chat-tools-close').click();
  await chat(local.id).click();
  await page.locator('#composer-folder-unbound').getByText('Sin carpeta').waitFor();
  await page.getByText('Sin contexto de proyecto', { exact: true }).waitFor();
  assert.equal(await page.locator('#chat-context-content').textContent(), '');
  await page.locator('#chat-project-filter').selectOption(matching[0].id);
  await chat(matching[1].remote.id).waitFor({ state: 'hidden' });
  await chat(matching[0].remote.id).waitFor();

  await page.setViewportSize({ width: 360, height: 800 });
  await page.locator('#chat-sidebar-toggle').click();
  await row(0).getByRole('button', { name: 'Nuevo chat SSH' }).click();
  assert.equal(await page.locator('#new-chat-location').inputValue(), servers[0].id);
  await page.locator('#title').fill('New SSH conversation');
  await page.locator('#new-chat-folder').fill(`${remoteFolder}///`);
  await page.locator('#create-chat').click();
  await page.getByText('Proyecto: Build plan · Resumen cargado: Summary 0', { exact: true }).waitFor();
  assert.match(await page.locator('#chat-context-label').getAttribute('title'), new RegExp(matching[0].id));
  assert.equal(await page.locator('#chat-context-content').textContent(), 'Context 0');
  const created = (await api('/sessions')).find(item => item.title === 'New SSH conversation');
  assert.equal(created.server_id, servers[0].id);
  assert.equal(created.project_id, matching[0].id);
  assert.equal(created.directory, remoteFolder);
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  assert.equal(testRequests, 0);
}

async function liveTools(page, { base, token, temp, api }) {
  const repo = join(temp, 'repo');
  const file = join(repo, 'fixture.txt');
  await mkdir(repo);
  const git = (...args) => execFileSync('git', ['-C', repo, ...args], { stdio: 'ignore' });
  git('init');
  await writeFile(file, 'Before\n');
  git('add', 'fixture.txt');
  git('-c', 'user.name=Workspace Test', '-c', 'user.email=workspace@example.test', 'commit', '-m', 'Fixture');
  await writeFile(file, 'After\n');
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(base);
  await signIn(page, token);
  await page.locator('[data-launch-tool="files"]').click();
  await page.locator('#workbench-directory').fill(repo);
  await page.locator('#workbench-folder-open').click();
  await page.locator('#workbench-tree').getByRole('button', { name: 'fixture.txt' }).click();
  const editor = page.locator('#workbench-file-text');
  await editor.waitFor();
  assert.equal(await editor.inputValue(), 'After\n');
  await page.locator('#workbench-file-changes').click();
  await page.locator('#workbench-file-diff').getByText(/\+After/).waitFor();
  await page.locator('[data-tool="changes"]').click();
  await page.locator('[data-workbench-git="diff"]').click();
  await page.locator('#workbench-git-output').getByText(/\+After/).waitFor();
  await page.locator('[data-tool="terminal"]').click();
  await page.locator('#terminal-local').click();
  await page.locator('#terminal-tabs').getByRole('button', { name: `Local · ${repo}` }).waitFor();
  await page.locator('#terminal-close').click();
  await page.locator('#terminal-status').getByText('Terminal cerrada.').waitFor();
  await page.locator('#show-workbench').click();
  await page.locator('#chat-main').waitFor({ state: 'hidden' });
  await page.locator('#show-chat').click();
  await page.locator('#chat-main').waitFor();
  await page.locator('#workbench').waitFor();

  const first = await api('/sessions', { title: 'Bound first', directory: repo });
  const second = await api('/sessions', { title: 'Bound second', directory: repo });
  await page.reload();
  await signIn(page, token);
  const folder = page.locator('#sessions').getByRole('list', { name: repo });
  const chat = item => folder.locator(`[data-session="${item.id}"]`);
  await chat(first).click();
  assert.equal(await folder.locator('button').count(), 2);
  await page.locator('#composer-device').filter({ hasText:'Equipo del motor' }).waitFor();
  await page.locator('#composer-folder').filter({ hasText:/^repo$/ }).waitFor();
  await page.locator('#composer-model').click();
  const modelDialog = page.locator('#chat-model-dialog');
  await modelDialog.waitFor();
  await modelDialog.locator('#chat-model-scope').filter({ hasText: first.title }).waitFor();
  await modelDialog.locator('#chat-model-status').getByText(/No hay modelos disponibles/).waitFor();
  await modelDialog.locator('#chat-model-close').click();
  await modelDialog.waitFor({ state: 'hidden' });
  await page.locator('#composer-model:focus').waitFor();

  await page.locator('#composer-folder-details > summary').press('Enter');
  await page.locator('#composer-folder-path').filter({ hasText:repo }).waitFor();
  await page.locator('#chat-tools-toggle').click();
  await page.locator('[data-tool="files"]').click();
  const boundDirectory = page.locator('#workbench-directory');
  assert.equal(await boundDirectory.inputValue(), repo);
  assert.equal(await boundDirectory.isEditable(), false);
  const boundFile = page.locator('#workbench-tree').getByRole('button', { name: 'fixture.txt' });
  const [opened] = await Promise.all([
    page.waitForResponse(`${base}/api/workbench/file`),
    boundFile.click(),
  ]);
  assert.equal(opened.status(), 200);
  assert.deepEqual(opened.request().postDataJSON(), {
    directory: repo, path: 'fixture.txt', session: first.id,
  });
  assert.equal((await opened.json()).text, 'After\n');
  await editor.waitFor();
  assert.equal(await editor.inputValue(), 'After\n');
  await page.locator('[data-tool="terminal"]').click();
  await page.locator('#terminal-local').click();
  const terminal = page.locator('#terminal-tabs').getByRole('button', { name: `Local · ${repo}` });
  await terminal.waitFor();
  await chat(second).click();
  await terminal.waitFor({ state: 'hidden' });
  await chat(first).click();
  await terminal.waitFor();
  await page.locator('#terminal-close').click();
  await terminal.waitFor({ state: 'hidden' });
}

async function main() {
  const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_EXECUTABLE });
  try {
    for (const [args, run] of [
      [['--demo'], emptyWorkflow],
      [['--demo'], demoWorkflow],
      [['--demo'], sshWorkspaces],
      [['--opencode-url', 'http://127.0.0.1:1'], liveTools],
    ]) {
      const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
      const errors = [];
      page.setDefaultTimeout(8000);
      page.on('pageerror', error => errors.push(error.message));
      await withDaemon(args, fixture => run(page, fixture));
      assert.deepEqual(errors, []);
      await page.close();
      console.log(`PASS ${run.name}`);
    }
  } finally {
    await browser.close();
  }
}

main().catch(error => { console.error(error); process.exitCode = 1; });
