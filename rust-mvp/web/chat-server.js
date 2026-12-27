import {patchDetails} from './servers.js';

const $ = id => document.getElementById(id);

function address(target) {
  const host = target.host.includes(':') ? '[' + target.host + ']' : target.host;
  return target.username + '@' + host + ':' + target.port +
    (target.via ? ' · vía ' + target.via : '');
}

export function drawChatPatches(container, snapshot) {
  const {target, report} = snapshot;
  const card = document.createElement('article');
  card.className = 'chat-patch-report';
  const heading = document.createElement('h2');
  heading.textContent = 'Informe de seguridad · ' + target.name;
  const endpoint = document.createElement('p');
  endpoint.className = 'patch-meta';
  endpoint.textContent = address(target);
  const {headline, dates, freshness, rows} = patchDetails(report);
  const count = document.createElement('strong');
  count.textContent = headline;
  const metadata = document.createElement('p');
  metadata.className = 'patch-meta';
  metadata.textContent = dates + ' · ' + freshness;
  card.append(heading, endpoint, count, metadata);
  if (rows.length) {
    const details = document.createElement('details');
    const label = document.createElement('summary');
    label.textContent = 'Ver paquetes y versiones';
    const list = document.createElement('ul');
    list.className = 'chat-patch-packages';
    list.append(...rows);
    details.append(label, list);
    card.append(details);
  }
  container.append(card);
}

export function setupChatServer(api, onComplete) {
  const card = $('chat-server');
  const search = $('chat-patch-search');
  const status = $('chat-server-status');
  const dialog = $('chat-patch-dialog');
  const password = $('chat-patch-password');
  const running = new Map();
  let selected = '';
  let binding;
  let version = 0;
  let confirmation;
  let reviewAttempt;

  function render(target) {
    card.hidden = !binding;
    if (!binding) return;
    $('chat-server-name').textContent = target?.name ?? 'Servidor SSH';
    $('chat-server-address').textContent = target ? address(target) : '';
    search.disabled = !target || running.has(selected);
  }

  async function select(id, serverId) {
    const view = ++version;
    selected = id;
    binding = serverId;
    if (dialog.open) dialog.close();
    password.value = '';
    status.textContent = '';
    render();
    if (!binding) return;
    if (running.has(id)) status.textContent = 'Consultando Ubuntu por SSH…';
    try {
      const target = await api('/sessions/' + id + '/server');
      if (view !== version) return;
      render(target);
      if (!target) status.textContent = 'Este servidor ya no está disponible.';
    } catch (error) { if (view === version) status.textContent = error.message; }
  }

  async function review(prompt = '') {
    if (!binding || running.has(selected) || dialog.open || reviewAttempt === version) return;
    const id = selected;
    const view = version;
    reviewAttempt = view;
    search.disabled = true;
    try {
      const target = await api('/sessions/' + id + '/server');
      if (view !== version) return;
      render(target);
      if (!target) {
        status.textContent = 'Este servidor ya no está disponible.';
        return;
      }
      confirmation = {id, target, prompt};
      $('chat-patch-destination').textContent = target.name + ' · ' + address(target);
      password.disabled = Boolean(target.via);
      $('chat-patch-password-label').hidden = password.disabled;
      password.value = '';
      status.textContent = '';
      if (!dialog.open) dialog.showModal();
    } catch (error) {
      if (view === version) {
        search.disabled = false;
        status.textContent = error.message;
      }
    } finally {
      if (reviewAttempt === view) reviewAttempt = undefined;
    }
  }

  search.onclick = () => void review();
  $('chat-patch-cancel').onclick = () => dialog.close();
  dialog.addEventListener('close', () => { password.value = ''; confirmation = undefined; });
  $('chat-patch-form').onsubmit = async event => {
    event.preventDefault();
    if (!confirmation || confirmation.id !== selected || running.has(selected)) return;
    const {id, target, prompt} = confirmation;
    const key = password.disabled ? '' : password.value;
    const operation = {};
    running.set(id, operation);
    password.value = '';
    dialog.close();
    render(target);
    status.textContent = 'Consultando Ubuntu por SSH…';
    try {
      await api('/sessions/' + id + '/patches', {
        revision:target.revision,
        ...(prompt ? {prompt} : {}),
        ...(key ? {password:key} : {}),
      });
      if (id === selected && running.get(id) === operation) {
        status.textContent = 'Informe guardado en esta conversación.';
        await onComplete(id, prompt);
      }
    } catch (error) {
      if (id === selected && running.get(id) === operation) status.textContent = error.message;
    } finally {
      if (running.get(id) === operation) {
        running.delete(id);
        if (id === selected) search.disabled = false;
      }
    }
  };

  function isPatchRequest(text) {
    if (!binding) return false;
    return /^\/parches\s*$/i.test(text) ||
      /^(?:por favor[ ,]+)?(?:pod[eé]s|puedes)?\s*(?:busc(?:a|á|ar)|revis(?:a|á|ar)|consult(?:a|á|ar)|verific(?:a|á|ar)|list(?:a|á|ar))(?=\s|$).*(?:parches|actualizaciones? de seguridad)/iu.test(text);
  }

  return {select, review, isPatchRequest, reset: () => { running.clear(); void select(''); }};
}
