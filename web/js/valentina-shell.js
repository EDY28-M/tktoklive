// Admin shell behaviour for the Valentina control pages (sidebar collapse/mobile, date chip, active nav, search).
// Mirrors the interaction of the Facturador PRO system panel without its SPA router.
(function () {
  var root = document.documentElement;
  var COMPACT_KEY = 'valentina_sidebar_compact';
  var collapse = document.querySelector('[data-system-collapse]');
  var menuButtons = document.querySelectorAll('[data-system-menu]');
  var menuClose = document.querySelector('[data-system-close]');
  var dateChip = document.querySelector('[data-system-date]');
  var search = document.querySelector('[data-config-search]');

  if (dateChip) {
    var now = new Date();
    var text = new Intl.DateTimeFormat('es-PE', {
      weekday: 'short',
      day: '2-digit',
      month: 'short',
      year: 'numeric',
      timeZone: 'America/Lima',
    })
      .format(now)
      .replace(/[.,]/g, '')
      .replace(/\s+de\s+/g, ' ')
      .toUpperCase();
    dateChip.textContent = text;
    dateChip.setAttribute('datetime', now.toISOString().slice(0, 10));
  }

  function applyCompact(compact) {
    root.classList.toggle('system-sidebar-compact', compact);
    if (!collapse) return;
    collapse.setAttribute('aria-expanded', String(!compact));
    collapse.setAttribute('aria-label', compact ? 'Expandir menú' : 'Contraer menú');
    var label = collapse.querySelector('span');
    if (label) label.textContent = compact ? 'Expandir menú' : 'Contraer menú';
  }

  try {
    if (window.localStorage && window.localStorage.getItem(COMPACT_KEY) === '1') applyCompact(true);
  } catch (error) {}

  if (collapse) {
    collapse.addEventListener('click', function () {
      var compact = !root.classList.contains('system-sidebar-compact');
      applyCompact(compact);
      try {
        if (window.localStorage) window.localStorage.setItem(COMPACT_KEY, compact ? '1' : '0');
      } catch (error) {}
    });
  }

  function setMenu(open) {
    root.classList.toggle('system-menu-open', open);
    document.body.style.overflow = open ? 'hidden' : '';
    if (menuClose) {
      if (open) menuClose.focus();
      else if (window.innerWidth < 768) menuClose.blur();
    }
  }

  Array.prototype.forEach.call(menuButtons, function (button) {
    button.addEventListener('click', function () {
      setMenu(!root.classList.contains('system-menu-open'));
    });
  });
  if (menuClose) menuClose.addEventListener('click', function () { setMenu(false); });
  window.addEventListener('resize', function () {
    if (window.innerWidth >= 768 && root.classList.contains('system-menu-open')) setMenu(false);
  });
  document.addEventListener('keydown', function (event) {
    if (event.key === 'Escape' && root.classList.contains('system-menu-open')) setMenu(false);
  });

  // Active navigation entry: same page (pathname) and, for section links, the hash in the address bar.
  function markActiveNavigation() {
    var path = window.location.pathname.replace(/\/+$/, '') || '/';
    var hash = window.location.hash || '';
    var links = document.querySelectorAll('.system-sidebar .system-nav-link');
    Array.prototype.forEach.call(links, function (link) {
      var url;
      try {
        url = new URL(link.getAttribute('href') || '', window.location.origin);
      } catch (error) {
        return;
      }
      var samePath = (url.pathname.replace(/\/+$/, '') || '/') === path;
      var sameHash = (url.hash || '') === hash;
      var active = samePath && sameHash;
      link.classList.toggle('is-active', active);
      if (active) link.setAttribute('aria-current', 'page');
      else link.removeAttribute('aria-current');
    });
  }
  markActiveNavigation();
  window.addEventListener('hashchange', markActiveNavigation);

  // Configuration search: filters the setting fields, expressions and route buttons by their visible text.
  function applySearch() {
    if (!search) return;
    var query = (search.value || '').trim().toLowerCase();
    var targets = document.querySelectorAll('[data-searchable]');
    Array.prototype.forEach.call(targets, function (element) {
      var text = (element.getAttribute('data-search-text') || element.textContent || '').toLowerCase();
      element.classList.toggle('vl-hidden', Boolean(query) && text.indexOf(query) === -1);
    });
  }
  if (search) {
    search.addEventListener('input', applySearch);
    search.addEventListener('search', applySearch);
  }
})();
