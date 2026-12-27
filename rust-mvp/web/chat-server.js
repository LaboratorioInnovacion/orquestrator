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
  const clone = $('chat-clone-open');
  const cloneDialog = $('chat-clone-dialog');
  const clonePassword = $('chat-clone-password');
  const cloneSubmit = $('chat-clone-submit');
  const cloneStatus = $('chat-clone-proposal');
  const running = new Map();
  let selected = '';
  let binding;
  let version = 0;
  let confirmation;
  let reviewAttempt;
  let cloneReview;

  function render(target) {
    card.hidden = !binding;
    if (!binding) return;
    $('chat-server-name').textContent = target?.name ?? 'Servidor SSH';
    $('chat-server-address').textContent = target ? address(target) : '';
    search.disabled = clone.disabled = !target || running.has(selected);
    $('chat-terminal-open').disabled = !target;
    $('chat-workspace-open').disabled = !target;
  }

  async function select(id, serverId) {
    const view = ++version;
    selected = id;
    binding = serverId;
    if (dialog.open) dialog.close();
    if (cloneDialog.open) cloneDialog.close();
    clonePassword.value = '';
    password.value = '';
    status.textContent = '';
    render();
    if (!binding) return;
    if (running.has(id)) status.textContent = running.get(id).progress;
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
    const operation = {progress: 'Consultando Ubuntu por SSH…'};
    running.set(id, operation);
    password.value = '';
    dialog.close();
    render(target);
    status.textContent = operation.progress;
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
        if (id === selected) search.disabled = clone.disabled = false;
      }
    }
  };

  async function reviewClone(prompt = '') {
    if (!binding || running.has(selected) || cloneDialog.open || dialog.open || reviewAttempt === version) return;
    const id = selected;
    const view = version;
    reviewAttempt = view;
    search.disabled = clone.disabled = true;
    try {
      const target = await api('/sessions/' + id + '/server');
      if (view !== version) return;
      render(target);
      if (!target) {
        status.textContent = 'Este servidor ya no está disponible.';
        return;
      }
      const repository = prompt.match(/https:\/\/github\.com\/[^\s<>()[\]{}"']+/i)?.[0] ?? '';
      const folder = repository.split('/').at(-1).replace(/\.git$/i, '');
      $('chat-clone-target').textContent = target.name + ' · ' + address(target);
      $('chat-clone-repo').value = repository;
      $('chat-clone-branch').value = 'main';
      $('chat-clone-folder').value = folder;
      clonePassword.value = '';
      clonePassword.disabled = Boolean(target.via);
      $('chat-clone-password-label').hidden = clonePassword.disabled;
      const review = {id, target, prompt};
      cloneReview = review;
      cloneDialog.showModal();
      cloneStatus.textContent = '';
      cloneSubmit.disabled = Boolean(repository);
      if (!repository) return;
      cloneStatus.textContent = 'Preparando una propuesta con Codex…';
      try {
        const proposal = await api('/sessions/' + id + '/git-clone/propose', {repository, instruction:prompt});
        if (cloneReview !== review || !cloneDialog.open) return;
        if ($('chat-clone-repo').value === repository) {
          if ($('chat-clone-branch').value === 'main') $('chat-clone-branch').value = proposal.branch;
          if ($('chat-clone-folder').value === folder) $('chat-clone-folder').value = proposal.folder;
        }
        cloneStatus.textContent = 'Revisá la rama y la carpeta antes de confirmar.';
      } catch (error) {
        if (cloneReview === review && cloneDialog.open) cloneStatus.textContent = error.message + ' Podés editar los campos.';
      } finally {
        if (cloneReview === review) cloneSubmit.disabled = false;
      }
    } catch (error) {
      if (view === version) {
        search.disabled = clone.disabled = false;
        status.textContent = error.message;
      }
    } finally {
      if (reviewAttempt === view) reviewAttempt = undefined;
    }
  }

  clone.onclick = () => void reviewClone();
  $('chat-clone-cancel').onclick = () => cloneDialog.close();
  cloneDialog.addEventListener('close', () => {
    clonePassword.value = '';
    cloneReview = undefined;
    // A closed proposal must not prevent opening another action.
    reviewAttempt = undefined;
  });
  $('chat-clone-form').onsubmit = async event => {
    event.preventDefault();
    if (cloneSubmit.disabled || !cloneReview || cloneReview.id !== selected || running.has(selected)) return;
    const {id, target, prompt} = cloneReview;
    const key = clonePassword.disabled ? '' : clonePassword.value;
    const operation = {progress: 'Clonando por SSH…'};
    const options = {
      repository: $('chat-clone-repo').value.trim(),
      branch: $('chat-clone-branch').value.trim(),
      folder: $('chat-clone-folder').value.trim(),
    };
    running.set(id, operation);
    clonePassword.value = '';
    cloneDialog.close();
    render(target);
    status.textContent = operation.progress;
    try {
      const result = await api('/sessions/' + id + '/git-clone', {
        revision:target.revision, options, ...(key ? {password:key} : {}),
      });
      if (id === selected && running.get(id) === operation) {
        status.textContent = result.succeeded ? 'Clonado registrado en este chat.' : 'El VPS no completó el clonado. Revisá el resultado en el chat.';
        await onComplete(id, prompt);
      }
    } catch (error) {
      if (id === selected && running.get(id) === operation) status.textContent = error.message;
    } finally {
      if (running.get(id) === operation) {
        running.delete(id);
        if (id === selected) search.disabled = clone.disabled = false;
      }
    }
  };

  function isCloneRequest(text) {
    return Boolean(binding && text.length <= 500 &&
      /^(?:git\s+clone|\/?clon(?:a|á|ar|e))(?=\s|$).*https:\/\/github\.com\//iu.test(text));
  }

  function isPatchRequest(text) {
    if (!binding) return false;
    return /^\/parches\s*$/i.test(text) ||
      /^(?:por favor[ ,]+)?(?:pod[eé]s|puedes)?\s*(?:busc(?:a|á|ar)|revis(?:a|á|ar)|consult(?:a|á|ar)|verific(?:a|á|ar)|list(?:a|á|ar))(?=\s|$).*(?:parches|actualizaciones? de seguridad)/iu.test(text);
  }

  return {select, review, reviewClone, isPatchRequest, isCloneRequest, reset: () => { running.clear(); void select(''); }};
}
