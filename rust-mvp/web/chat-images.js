const MiB = 1024 * 1024;
const allowed = new Set(['image/png', 'image/jpeg', 'image/webp']);

export function setupImages(getToken, draftChanged) {
  const $ = id => document.getElementById(id);
  const form = $('compose');
  const add = $('image-add');
  const picker = $('image-picker');
  const tray = $('image-draft');
  const status = $('image-status');
  const viewer = $('image-viewer');
  const expanded = $('image-expanded');
  let draft = [];
  let locked = false;
  let history = new AbortController();
  const historyUrls = new Set();
  const pending = new WeakMap();

  function lightbox(url, name) {
    expanded.src = url;
    expanded.alt = name;
    if (!viewer.open) viewer.showModal();
  }

  function thumbnail(url, name) {
    const preview = document.createElement('button');
    preview.type = 'button';
    preview.className = 'image-preview';
    preview.setAttribute('aria-label', 'Ampliar ' + name);
    const img = document.createElement('img');
    img.alt = '';
    img.src = url;
    preview.append(img);
    preview.onclick = () => lightbox(url, name);
    return preview;
  }

  function render() {
    tray.hidden = draft.length === 0;
    tray.replaceChildren(...draft.map(({file, url}, index) => {
      const item = document.createElement('li');
      const name = file.name || 'Imagen ' + (index + 1);
      const remove = document.createElement('button');
      remove.type = 'button';
      remove.className = 'secondary image-remove';
      remove.textContent = 'Quitar';
      remove.disabled = locked;
      remove.setAttribute('aria-label', 'Quitar ' + name);
      remove.onclick = () => {
        if (viewer.open) viewer.close();
        URL.revokeObjectURL(url);
        draft = draft.filter(entry => entry.url !== url);
        status.textContent = '';
        render();
        draftChanged();
        (tray.querySelectorAll('.image-remove')[Math.min(index, draft.length - 1)] || add).focus();
      };
      item.append(thumbnail(url, name), remove);
      return item;
    }));
  }

  function attach(files) {
    if (locked) return;
    let total = draft.reduce((size, entry) => size + entry.file.size, 0);
    const problems = new Set();
    for (const file of files) {
      if (!allowed.has(file.type)) problems.add('Usá PNG, JPEG o WebP.');
      else if (!file.size || file.size > 4 * MiB) problems.add('Cada imagen puede pesar hasta 4 MB.');
      else if (draft.length >= 4 || total + file.size > 8 * MiB) problems.add('Hasta cuatro imágenes y 8 MB por mensaje.');
      else {
        total += file.size;
        draft.push({file, url: URL.createObjectURL(file)});
      }
    }
    status.textContent = [...problems].join(' ');
    render();
    draftChanged();
  }

  add.onclick = () => picker.click();
  picker.onchange = () => {
    attach(picker.files);
    picker.value = '';
  };
  form.addEventListener('paste', event => {
    const files = Array.from(event.clipboardData?.files ?? []).filter(file => file.type.startsWith('image/'));
    if (!files.length) return;
    event.preventDefault();
    attach(files);
  });
  form.addEventListener('dragover', event => {
    if (event.dataTransfer?.types.includes('Files')) event.preventDefault();
  });
  form.addEventListener('drop', event => {
    if (!event.dataTransfer?.files.length) return;
    event.preventDefault();
    attach(event.dataTransfer.files);
  });
  $('image-close').onclick = () => viewer.close();
  viewer.addEventListener('close', () => expanded.removeAttribute('src'));

  function clearDraft() {
    if (viewer.open) viewer.close();
    for (const entry of draft) URL.revokeObjectURL(entry.url);
    draft = [];
    status.textContent = '';
    render();
  }

  function clearHistory() {
    if (viewer.open) viewer.close();
    history.abort();
    history = new AbortController();
    for (const url of historyUrls) URL.revokeObjectURL(url);
    historyUrls.clear();
  }

  const observer = new IntersectionObserver(entries => {
    for (const {target, isIntersecting} of entries) {
      if (!isIntersecting || !target.isConnected) continue;
      observer.unobserve(target);
      void pending.get(target)?.();
      pending.delete(target);
    }
  }, {rootMargin: '160px'});

  function showSent(frame, run, count) {
    if (!count) return;
    const gallery = document.createElement('ul');
    gallery.className = 'message-images';
    gallery.setAttribute('aria-label', 'Imágenes enviadas');
    frame.append(gallery);
    const owner = getToken();
    const {signal} = history;
    for (let slot = 0; slot < count; slot++) {
      const item = document.createElement('li');
      item.textContent = 'Imagen ' + (slot + 1);
      gallery.append(item);
      pending.set(item, async () => {
        if (signal.aborted) return;
        try {
          const response = await fetch('/api/runs/' + encodeURIComponent(run) + '/images/' + slot,
            {headers: owner === 'web-session' ? {} : {Authorization: 'Bearer ' + owner}, signal});
          if (!response.ok) throw new Error('Imagen no disponible');
          const blob = await response.blob();
          if (signal.aborted || !item.isConnected) return;
          const url = URL.createObjectURL(blob);
          historyUrls.add(url);
          item.replaceChildren(thumbnail(url, 'imagen enviada ' + (slot + 1)));
        } catch {
          if (!signal.aborted && item.isConnected) item.textContent = 'Imagen no disponible';
        }
      });
      observer.observe(item);
      signal.addEventListener('abort', () => observer.unobserve(item), {once: true});
    }
  }

  function payload() {
    return Promise.all(draft.map(({file}) => new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve({mime:file.type, base64:reader.result.split(',', 2)[1]});
      reader.onerror = () => reject(new Error('No se pudo leer una de las imágenes.'));
      reader.readAsDataURL(file);
    })));
  }

  return {
    count: () => draft.length, clearDraft, clearHistory, showSent, payload,
    lock(value) {
      if (locked === value) return;
      locked = value;
      add.disabled = value;
      render();
    },
  };
}
