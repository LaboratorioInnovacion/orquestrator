import {api, openProviderConnection} from './app.js';

if (document.body.classList.contains('desktop')) {
  startDesktop();
}

function startDesktop() {
  const $ = id => document.getElementById(id);
  const top = document.querySelector('.top');
  const create = (tag, text) => {
    const node = document.createElement(tag);
    node.textContent = text;
    return node;
  };

  const palette = document.createElement('dialog');
  palette.className = 'desktop-palette';
  palette.setAttribute('aria-label', 'Paleta de comandos');
  const filter = document.createElement('input');
  filter.placeholder = 'Buscar un comando';
  filter.setAttribute('aria-label', filter.placeholder);
  const commands = document.createElement('ul');
  palette.append(filter, commands);
  document.body.append(palette);

  const update = create('button', 'Buscar actualización');
  update.type = 'button';
  update.id = 'desktop-update';
  update.onclick = () => { location.assign('/desktop/update'); };
  top.insertBefore(update, $('logout'));

  const updatePanel = document.createElement('dialog');
  updatePanel.className = 'desktop-palette';
  updatePanel.setAttribute('aria-label', 'Actualización de Orquestrator');
  const status = create('p', '');
  status.setAttribute('role', 'status');
  const accept = create('button', 'Instalar');
  accept.type = 'button';
  accept.hidden = true;
  accept.onclick = () => { accept.disabled = true; location.assign('/desktop/install'); };
  const dismiss = create('button', 'Cerrar');
  dismiss.type = 'button';
  dismiss.className = 'secondary';
  dismiss.onclick = () => updatePanel.close();
  const config = document.createElement('form');
  config.hidden = true;
  const endpoint = document.createElement('input');
  endpoint.type = 'url';
  endpoint.required = true;
  endpoint.placeholder = 'http://192.168.1.20:8400/latest.json';
  const key = document.createElement('textarea');
  key.required = true;
  key.rows = 2;
  const endpointLabel = create('label','Manifiesto en la red local');
  const keyLabel = create('label','Clave pública de firma');
  endpointLabel.append(endpoint);
  keyLabel.append(key);
  const restore = create('button', 'Restaurar canal predeterminado');
  restore.type = 'button';
  restore.className = 'secondary';
  restore.hidden = true;
  config.append(endpointLabel, keyLabel, create('button', 'Guardar servidor'), restore);
  restore.onclick = async () => {
    restore.disabled = true;
    try {
      await api('/desktop/update-config', undefined, 'DELETE');
      config.hidden = true;
      update.click();
    } catch (error) {
      status.textContent = error.message;
    } finally {
      restore.disabled = false;
    }
  };
  const configure = create('button','Configurar servidor');
  configure.type = 'button';
  configure.className = 'secondary';
  configure.onclick = async () => {
    configure.disabled = true;
    accept.hidden = true;
    try {
      const data = await api('/desktop/update-config');
      endpoint.value = data?.endpoint ?? '';
      key.value = data?.public_key ?? '';
      restore.hidden = !data;
      config.hidden = false;
      endpoint.focus();
    } catch (error) { status.textContent = error.message; }
    finally { configure.disabled = false; }
  };
  config.onsubmit = async event => {
    event.preventDefault();
    try {
      await api('/desktop/update-config',{endpoint:endpoint.value.trim(),public_key:key.value.trim()});
      config.hidden = true;
      status.textContent = 'Servidor guardado. Volvé a buscar una actualización.';
    } catch (error) { status.textContent = error.message; }
  };
  updatePanel.append(status, accept, configure, dismiss, config);
  document.body.append(updatePanel);
  window.onDesktopUpdate = ({text, install, busy}) => {
    status.textContent = text;
    accept.hidden = !install;
    accept.disabled = !!busy;
    configure.disabled = !!busy;
    config.hidden = true;
    if (!updatePanel.open) updatePanel.showModal();
  };

  const entries = [
    ['Nueva sesión', 'Ctrl+N', () => { $('show-chat').click(); $('new-chat').click(); }],
    ['Abrir sesiones', 'Ctrl+O', () => {
      $('show-chat').click();
      if ($('chat-sidebar').hidden) $('chat-sidebar-toggle').click();
      $('chat-sidebar').querySelector('.chat-entry:not([hidden]) button')?.focus();
    }],
    ['/models · Modelo de esta conversación', 'Ctrl+M', () => { $('show-chat').click(); $('composer-model').click(); }],
    ['/connect · Proveedor y conexión', '', () => openProviderConnection()],
    ['Proyectos', '', () => $('show-projects').click()],
    ['Servidores SSH', '', () => $('show-servers').click()],
    ['Cancelar ejecución', 'Esc', () => { if (!$('cancel').hidden) $('cancel').click(); }],
    ['Buscar actualización', '', () => update.click()]
  ];
  let selected = 0;
  function buttons() { return [...commands.querySelectorAll('button')]; }
  function highlight() {
    for (const [index, button] of buttons().entries()) {
      button.setAttribute('aria-selected', String(index === selected));
    }
  }
  function draw() {
    const query = filter.value.trim().toLowerCase();
    commands.replaceChildren(...entries.filter(([text]) => text.toLowerCase().includes(query)).map(([text,key,action]) => {
      const row = document.createElement('li');
      const button = create('button', text);
      button.type = 'button';
      if (key) button.append(create('kbd', key));
      button.onclick = () => { palette.close(); action(); };
      row.append(button);
      return row;
    }));
    selected = 0;
    highlight();
  }
  filter.oninput = draw;
  filter.onkeydown = event => {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      const end = Math.max(0,buttons().length - 1);
      selected = Math.max(0,Math.min(end,selected + (event.key === 'ArrowDown' ? 1 : -1)));
      highlight();
    } else if (event.key === 'Enter') {
      event.preventDefault();
      buttons()[selected]?.click();
    }
  };

  const trigger = create('button', 'Comandos');
  trigger.type = 'button';
  trigger.id = 'desktop-commands';
  trigger.onclick = () => {
    if (palette.open) { palette.close(); return; }
    filter.value = '';
    draw();
    palette.showModal();
    filter.focus();
  };
  top.insertBefore(trigger, update);

  document.addEventListener('keydown', event => {
    const key = event.key.toLowerCase();
    if (!(event.ctrlKey || event.metaKey) || updatePanel.open || !$('workspace-nav') || $('workspace-nav').hidden) return;
    if (key === 'p') { event.preventDefault(); trigger.click(); }
    if (!palette.open) {
      const commands = {n:entries[0][2],o:entries[1][2],m:entries[2][2]};
      if (Object.hasOwn(commands,key)) { event.preventDefault(); commands[key](); }
    }
  });
}
