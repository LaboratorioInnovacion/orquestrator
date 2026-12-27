const $ = id => document.getElementById(id);
const status = {
  ok:'Conexión SSH verificada.',
  demo:'Prueba simulada. Usá la app normal para conectar tu VPS.',
  authentication:'El servidor rechazó la autenticación SSH. Revisá el usuario y la contraseña, o comprobá que tu clave esté autorizada en el VPS.',
  host_key:'La clave del host no coincide o no se pudo verificar. Revisá la huella guardada del destino y, si corresponde, la del bastión.',
  dns:'El nombre DNS no se pudo resolver desde esta computadora. Revisá la dirección o probá con la IP.',
  refused:'El destino rechazó la conexión al puerto indicado. Revisá el puerto y si el servicio SSH está activo.',
  unreachable:'No hay una ruta al destino SSH. Revisá la red, la VPN o el bastión.',
  remote_command:'La sesión SSH no pudo ejecutar la comprobación. Revisá si el usuario está limitado a SFTP u otro comando.',
  failed:'La prueba SSH falló. Revisá la red, la clave de host y las credenciales SSH.',
  timeout:'La prueba SSH agotó el tiempo de espera.',
  cancelled:'Prueba cancelada.',
  client_missing:'Activá el cliente OpenSSH del sistema para probar conexiones.',
  local_error:'No se pudo iniciar la prueba SSH.'
};

export function setupServers(api) {
  const workspace = $('server-workspace');
  const form = $('server-form');
  const list = $('server-list');
  const test = $('server-test');
  const remove = $('server-remove');
  const save = $('server-save');
  const keyField = $('server-key');
  const discover = $('server-discover');
  const passwordField = $('server-password');
  const jump = $('server-jump');

  function resetPassword() {
    passwordField.value = '';
    passwordField.disabled = Boolean(jump.value);
    $('server-password-field').hidden = passwordField.disabled;
  }

  function takePassword() {
    const password = passwordField.disabled ? '' : passwordField.value;
    passwordField.value = '';
    return password;
  }
  const notice = message => { $('server-notice').textContent = message; };
  let items = [];
  let selected;
  let generation = 0;
  let editVersion = 0;
  let inFlight = new Set();
  let discoveryVersion = 0;
  let candidate;

  function clearCandidate() {
    discoveryVersion++;
    candidate = undefined;
    discover.disabled = false;
    $('server-candidate').hidden = true;
    $('server-discovery-status').hidden = true;
  }

  function discoveryNotice(message) {
    const label = $('server-discovery-status');
    label.textContent = message;
    label.hidden = false;
  }

  function updateResult() {
    const busy = inFlight.has(selected?.id);
    test.disabled = save.disabled = remove.disabled = busy;
    $('server-result').textContent = busy ? 'Probando conexión SSH…'
      : status[selected?.last_test] ?? (selected ? 'Conexión sin comprobar.' : '');
  }

  function keyState() {
    const hasKey = Boolean(keyField.value.trim());
    discover.classList.toggle('secondary', hasKey);
    save.classList.toggle('secondary', !hasKey);
    $('server-key-state').textContent = hasKey ? 'Clave lista para verificar' : 'Falta confirmar la clave';
  }

  function renderList() {
    const focused = list.contains(document.activeElement) ? document.activeElement.dataset.serverId : undefined;
    let restoreFocus;
    list.replaceChildren(...items.map(item => {
      const row = document.createElement('li');
      const action = document.createElement('button');
      const summary = document.createElement('small');
      action.type = 'button';
      action.textContent = item.name;
      const target = item.host.includes(':') ? '[' + item.host + ']' : item.host;
      const state = inFlight.has(item.id) ? 'Probando…' : item.last_test === 'ok' ? 'Verificado'
        : item.last_test === 'demo' ? 'Demo' : item.last_test ? 'Revisar conexión' : 'Pendiente';
      summary.textContent = target + ':' + item.port + ' · ' + state;
      action.append(summary);
      action.dataset.serverId = item.id;
      action.setAttribute('aria-label',item.name);
      action.setAttribute('aria-description',summary.textContent);
      if (item.id === focused) restoreFocus = action;
      if (item.id === selected?.id) action.setAttribute('aria-current','true');
      action.onclick = () => edit(item);
      row.append(action);
      return row;
    }));
    restoreFocus?.focus();
  }

  function edit(item) {
    editVersion++;
    clearCandidate();
    selected = item;
    form.hidden = false;
    $('server-save').disabled = false;
    remove.disabled = false;
    notice('');
    $('server-heading').textContent = item ? 'Editar servidor' : 'Añadir servidor';
    $('server-name').value = item?.name ?? '';
    $('server-host').value = item?.host ?? '';
    $('server-port').value = item?.port ?? 22;
    $('server-user').value = item?.username ?? '';
    keyField.value = item?.host_key ?? '';
    $('server-manual-key').open = false;
    jump.replaceChildren(new Option('Conexión directa',''), ...items
      .filter(server => !server.jump && server.id !== item?.id)
      .map(server => new Option(server.name,server.id)));
    jump.value = item?.jump ?? '';
    resetPassword();
    test.hidden = remove.hidden = !item;
    keyState();
    updateResult();
    renderList();
  }

  function hide() {
    generation++;
    clearCandidate();
    resetPassword();
    workspace.hidden = true;
  }

  function reset() {
    hide();
    items = [];
    selected = undefined;
    inFlight = new Set();
    list.replaceChildren();
    form.reset();
    form.hidden = true;
  }

  async function show() {
    const view = ++generation;
    workspace.hidden = false;
    form.hidden = true;
    list.replaceChildren();
    notice('Cargando servidores…');
    try {
      items = await api('/servers').then(result => view === generation ? result : items);
      if (view !== generation) return;
      const current = items.find(item => item.id === selected?.id);
      edit(current ?? items[0]);
    } catch (error) { if (view === generation) notice(error.message); }
  }

  $('server-new').onclick = () => { edit(); $('server-host').focus(); };

  for (const field of ['server-host','server-port','server-jump']) {
    $(field).addEventListener('input', () => {
      clearCandidate();
      keyField.value = '';
      keyState();
    });
  }
  jump.addEventListener('input', resetPassword);
  keyField.oninput = () => { clearCandidate(); keyState(); };

  discover.onclick = async () => {
    const host = $('server-host');
    const port = $('server-port');
    if (!host.reportValidity() || !port.reportValidity()) return;
    clearCandidate();
    const version = discoveryVersion;
    discover.disabled = true;
    discoveryNotice('Detectando la clave del host…');
    try {
      const result = await api('/servers/discover-key', {
        host:host.value, port:port.valueAsNumber, jump:$('server-jump').value || null
      });
      if (version !== discoveryVersion) return;
      candidate = result.key;
      $('server-fingerprint').textContent = result.fingerprint;
      $('server-fingerprint-help').textContent = selected?.host_key && selected.host_key !== candidate
        ? 'La clave es distinta de la guardada. Compará la nueva huella con la de la consola de confianza del VPS.'
        : 'Compará la huella con la que figura en la consola de confianza del VPS antes de confirmar.';
      $('server-candidate').hidden = false;
      if (result.demo) discoveryNotice('Huella simulada de la demo.');
      else $('server-discovery-status').hidden = true;
      $('server-trust').focus();
    } catch (error) { if (version === discoveryVersion) discoveryNotice(error.message); }
    finally { if (version === discoveryVersion) discover.disabled = false; }
  };

  $('server-trust').onclick = () => {
    if (!candidate) return;
    keyField.value = candidate;
    clearCandidate();
    keyState();
    discoveryNotice('Huella confirmada.');
    (form.checkValidity() ? save : $('server-user')).focus();
  };
  $('server-reject').onclick = () => { clearCandidate(); discover.focus(); };

  form.onsubmit = async event => {
    event.preventDefault();
    if (!keyField.value.trim()) {
      discoveryNotice('Detectá la clave del host y confirmá la huella para continuar.');
      discover.focus();
      return;
    }
    const view = generation;
    const editor = editVersion;
    const host = $('server-host').value.trim();
    const password = takePassword();
    save.disabled = true;
    try {
      const result = await api(selected ? '/servers/' + selected.id : '/servers',{
        name:$('server-name').value.trim() || host.slice(0,100),host,
        port:$('server-port').valueAsNumber,username:$('server-user').value,
        host_key:keyField.value,jump:$('server-jump').value || null
      });
      const refreshed = await api('/servers');
      if (view !== generation) return;
      items = refreshed;
      if (editor === editVersion) { edit(result); notice('Servidor guardado.'); }
      else renderList();
      void testStored(result.id, password);
    } catch (error) { if (view === generation && editor === editVersion) notice(error.message); }
    finally { if (view === generation && editor === editVersion) save.disabled = false; }
  };

  async function testStored(id, password) {
    const running = inFlight;
    if (running.has(id)) return;
    running.add(id);
    if (selected?.id === id) updateResult();
    renderList();
    try {
      const result = await api('/servers/' + id + '/test', password ? {password} : {});
      if (running !== inFlight) return;
      items = items.map(item => item.id === id ? result : item);
      if (selected?.id === id) selected = result;
    } catch (error) {
      if (running === inFlight && selected?.id === id && !workspace.hidden) notice(error.message);
    } finally {
      running.delete(id);
      if (running === inFlight && !workspace.hidden) {
        if (selected?.id === id) updateResult();
        renderList();
      }
    }
  }
  test.onclick = () => { if (selected) void testStored(selected.id, takePassword()); };

  remove.onclick = async () => {
    const id = selected.id;
    if (!window.confirm('¿Eliminar este servidor del inventario?')) return;
    const view = generation;
    const editor = editVersion;
    remove.disabled = true;
    try {
      await api('/servers/' + id, undefined, 'DELETE');
      if (view !== generation) return;
      items = items.filter(item => item.id !== id);
      if (editor === editVersion) { edit(items[0]); notice('Servidor eliminado.'); }
      else renderList();
    } catch (error) { if (view === generation && editor === editVersion) notice(error.message); }
    finally { if (view === generation && editor === editVersion) remove.disabled = false; }
  };
  return {show,hide,reset};
}
