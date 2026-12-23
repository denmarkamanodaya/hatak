const $ = id => document.getElementById(id);
const ask = m => chrome.runtime.sendMessage(m);
async function check() {
  const r = await ask({ path: '/ping' });
  $('state').textContent = r.ok ? 'Connected to Hatak.' : r.error === 'wrong pairing code' ? 'That pairing code doesn’t match.' : 'Hatak isn’t open.';
}
chrome.storage.local.get(['token', 'capture']).then(s => { $('token').value = s.token || ''; $('capture').checked = !!s.capture; check(); });
$('token').oninput = async () => { await chrome.storage.local.set({ token: $('token').value.trim() }); check(); };
$('capture').onchange = () => chrome.storage.local.set({ capture: $('capture').checked });
$('page').onclick = async () => {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  const r = await ask({ path: '/add', body: { url: tab.url } });
  if (r.ok) window.close(); else $('state').textContent = r.error === 'wrong pairing code' ? 'Add the pairing code first.' : 'Open Hatak, then try again.';
};
