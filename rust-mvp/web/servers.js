const $ = id => document.getElementById(id);
const status = {
  ok:'Conexión SSH verificada.',
  demo:'Prueba simulada. Usá la app normal para conectar tu VPS.',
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
  const notice = message => { $('server-notice').textContent = message; };
  let items = [];
  let selected;
  let generation = 0;
  let editVersion = 0;
  let inFlight = new Set();

  function updateResult() {
    const busy = inFlight.has(selected?.id);
    test.disabled = busy;
    $('server-result').textContent = busy ? 'Probando conexión SSH…'
      : status[selected?.last_test] ?? (selected ? 'Conexión sin comprobar.' : '');
  }

  function renderList() {
    list.replaceChildren(...items.map(item => {
      const row = document.createElement('li');
      const action = document.createElement('button');
      action.type = 'button';
      action.textContent = item.name;
      if (item.id === selected?.id) action.setAttribute('aria-current','true');
      action.onclick = () => edit(item);
      row.append(action);
      return row;
    }));
  }

  function edit(item) {
    editVersion++;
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
    $('server-key').value = item?.host_key ?? '';
    const jump = $('server-jump');
    jump.replaceChildren(new Option('Conexión directa',''), ...items
      .filter(server => !server.jump && server.id !== item?.id)
      .map(server => new Option(server.name,server.id)));
    jump.value = item?.jump ?? '';
    test.hidden = remove.hidden = !item;
    updateResult();
    renderList();
  }

  function hide() {
    generation++;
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

  $('server-new').onclick = () => { edit(); $('server-name').focus(); };
  form.onsubmit = async event => {
    event.preventDefault();
    const view = generation;
    const editor = editVersion;
    const save = $('server-save');
    save.disabled = true;
    try {
      const result = await api(selected ? '/servers/' + selected.id : '/servers',{
        name:$('server-name').value,host:$('server-host').value,
        port:$('server-port').valueAsNumber,username:$('server-user').value,
        host_key:$('server-key').value,jump:$('server-jump').value || null
      });
      const refreshed = await api('/servers');
      if (view !== generation) return;
      items = refreshed;
      if (editor === editVersion) { edit(result); notice('Servidor guardado.'); }
      else renderList();
    } catch (error) { if (view === generation && editor === editVersion) notice(error.message); }
    finally { if (view === generation && editor === editVersion) save.disabled = false; }
  };

  test.onclick = async () => {
    const id = selected.id;
    const running = inFlight;
    running.add(id);
    updateResult();
    try {
      const result = await api('/servers/' + id + '/test',{});
      if (running !== inFlight) return;
      items = items.map(item => item.id === id ? result : item);
      if (selected?.id === id) selected = result;
    } catch (error) {
      if (running === inFlight && selected?.id === id && !workspace.hidden) notice(error.message);
    } finally {
      running.delete(id);
      if (running === inFlight && selected?.id === id && !workspace.hidden) updateResult();
    }
  };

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
