/* Shinri Hub bridge: exposes the Electron `window.electron` API on top of the
   Tauri IPC, plus the Linux frameless-window fixes (drag strip + F11). */
(function () {
  'use strict';

  var tauri = window.__TAURI__;
  if (!tauri || !tauri.core || !tauri.core.invoke) {
    console.error('[bridge] __TAURI__ is not available');
    return;
  }

  function wrapError(error) {
    if (error instanceof Error) return error;
    if (typeof error === 'string') return new Error(error);
    if (error && typeof error.message === 'string') return new Error(error.message);
    try {
      return new Error(JSON.stringify(error));
    } catch (e) {
      return new Error(String(error));
    }
  }

  // event name -> { callbacks: [], unlisten: fn|null, pending: bool }
  var listeners = Object.create(null);

  function ensure(event) {
    if (!listeners[event]) {
      listeners[event] = { callbacks: [], unlisten: null, pending: false };
    }
    return listeners[event];
  }

  function detach(event, record) {
    if (record.unlisten) {
      try { record.unlisten(); } catch (e) { /* ignore */ }
      record.unlisten = null;
    }
    record.pending = false;
    delete listeners[event];
  }

  function attach(event, record) {
    if (record.unlisten || record.pending) return;
    record.pending = true;
    tauri.event
      .listen('st-event-' + event, function (event_) {
        var payload = event_ && event_.payload;
        var args = Array.isArray(payload) ? payload : [payload];
        var callbacks = record.callbacks.slice();
        for (var i = 0; i < callbacks.length; i += 1) {
          try {
            callbacks[i].apply(null, args);
          } catch (error) {
            console.error('[bridge] listener failed for ' + event, error);
          }
        }
      })
      .then(function (unlisten) {
        record.pending = false;
        if (record.callbacks.length === 0) {
          try { unlisten(); } catch (e) { /* ignore */ }
          return;
        }
        record.unlisten = unlisten;
      })
      .catch(function (error) {
        record.pending = false;
        console.error('[bridge] listen failed for ' + event, error);
      });
  }

  var bridge = {
    invoke: function (channel) {
      var args = Array.prototype.slice.call(arguments, 1);
      return tauri.core
        .invoke('ipc_invoke', { channel: channel, args: args })
        .catch(function (error) {
          throw wrapError(error);
        });
    },
    send: function (channel) {
      var args = Array.prototype.slice.call(arguments, 1);
      tauri.core
        .invoke('ipc_send', { channel: channel, args: args })
        .catch(function (error) {
          console.error('[bridge] send failed for ' + channel, error);
        });
    },
    on: function (event, callback) {
      if (typeof event !== 'string' || typeof callback !== 'function') return;
      var record = ensure(event);
      record.callbacks.push(callback);
      attach(event, record);
    },
    removeListener: function (event, callback) {
      if (typeof event !== 'string' || typeof callback !== 'function') return;
      var record = listeners[event];
      if (!record) return;
      var index = record.callbacks.indexOf(callback);
      if (index >= 0) record.callbacks.splice(index, 1);
      if (record.callbacks.length === 0) detach(event, record);
    },
    removeAllListeners: function (event) {
      var record = listeners[event];
      if (!record) return;
      record.callbacks = [];
      detach(event, record);
    },
  };

  Object.defineProperty(window, 'electron', {
    value: bridge,
    writable: false,
    configurable: false,
    enumerable: false,
  });

  /* ---- Linux frameless window fixes ---------------------------------- */

  var STYLE_ID = '__st_region_fix';
  var STRIP_ID = '__st_drag_strip';

  var STYLE =
    '#__st_drag_strip{position:fixed;top:0;left:0;right:0;height:8px;' +
    'z-index:2147483647;cursor:default;-webkit-app-region:drag}';

  function toggleFullscreen() {
    tauri.core.invoke('toggle_fullscreen').catch(function (error) {
      console.error('[bridge] fullscreen toggle failed', error);
    });
  }

  function installWindowFixes() {
    if (!document.documentElement) return;

    if (!document.getElementById(STYLE_ID)) {
      var style = document.createElement('style');
      style.id = STYLE_ID;
      style.textContent = STYLE;
      (document.head || document.documentElement).appendChild(style);
    }

    if (!document.getElementById(STRIP_ID)) {
      var strip = document.createElement('div');
      strip.id = STRIP_ID;
      strip.setAttribute('data-tauri-drag-region', '');
      strip.setAttribute('aria-hidden', 'true');
      strip.addEventListener(
        'dblclick',
        function (event) {
          event.preventDefault();
          tauri.core.invoke('plugin:window|internal_toggle_maximize', { label: 'main' }).catch(function () {});
        },
        false
      );
      (document.body || document.documentElement).appendChild(strip);
    }
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', installWindowFixes, { once: true });
  } else {
    installWindowFixes();
  }

  window.addEventListener(
    'keydown',
    function (event) {
      if (event.key === 'F11' || event.keyCode === 122) {
        event.preventDefault();
        event.stopPropagation();
        toggleFullscreen();
      }
    },
    true
  );
})();
