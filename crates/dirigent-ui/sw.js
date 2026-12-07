// Dirigent service worker (ADR 0006). Web Push only: it shows notifications and opens the app on click.
// It is one hand-written file: no bundler, no imports, no network interception, no storage API.
'use strict';

// Title used when the push payload cannot be parsed.
const FALLBACK_TITLE = 'Dirigent';
// A session id is accepted in the URL fragment only in this exact shape.
const SESSION_ID_PATTERN = /^[A-Za-z0-9_-]{1,64}$/;

// Returns the session id when it is a valid id, otherwise an empty string.
function validSession(value) {
  return typeof value === 'string' && SESSION_ID_PATTERN.test(value) ? value : '';
}

// Reads title, body and session from the push payload. Any parse failure keeps the fixed title.
function readPayload(event) {
  const shown = { title: FALLBACK_TITLE, body: '', session: '' };
  try {
    const data = event.data.json();
    if (data && typeof data.title === 'string') {
      shown.title = data.title;
    }
    if (data && typeof data.body === 'string') {
      shown.body = data.body;
    }
    shown.session = validSession(data && data.session);
  } catch (_error) {
    shown.title = FALLBACK_TITLE;
    shown.body = '';
    shown.session = '';
  }
  return shown;
}

self.addEventListener('push', (event) => {
  const shown = readPayload(event);
  event.waitUntil(
    self.registration.showNotification(shown.title, {
      body: shown.body,
      data: { session: shown.session },
    }),
  );
});

// Focuses an open window of the app, or opens a new one at `/`. The session id goes into the fragment.
async function focusOrOpen(session) {
  const target = session ? '/#session=' + session : '/';
  const windows = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
  if (windows.length > 0) {
    const client = windows[0];
    await client.focus();
    return;
  }
  await self.clients.openWindow(target);
}

self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  const session = validSession(event.notification.data && event.notification.data.session);
  event.waitUntil(focusOrOpen(session));
});
