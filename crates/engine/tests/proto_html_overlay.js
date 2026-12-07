// Plays an exported prototype page's script (the HTML comes on stdin) against a small stand-in for
// a screen with two overlays, the way a viewer clicks and tabs through it. Run by
// `proto_html_tests::overlay_script_opens_closes_and_keeps_the_rest_out_of_reach`.
const html = require('fs').readFileSync(0, 'utf8');
const js = html.slice(html.indexOf('<script>') + 8, html.lastIndexOf('<' + '/script>'));

let focused = null;
function el(attrs, parent) {
  const e = { attrs, parent, parentNode: parent, children: [], dataset: {}, hidden: 'hidden' in attrs, inert: false };
  if ('data-out' in attrs) e.dataset.out = '';
  if (parent) parent.children.push(e);
  e.firstChild = null;
  e.getAttribute = n => (n in attrs ? attrs[n] : null);
  e.hash = (attrs.href || '').startsWith('#') ? attrs.href : '';
  const is = sel => (sel === 'a' ? 'href' in attrs : (attrs.class || '').split(' ').includes(sel.slice(1)));
  e.closest = sel => { for (let x = e; x; x = x.parent) if (x.is(sel)) return x; return null; };
  e.is = is;
  e.focus = () => { if (!blocked(e) && shown(e)) focused = e; };
  return e;
}
const shown = e => { for (let x = e; x; x = x.parent) if (x.hidden) return false; return true; };
const blocked = e => { for (let x = e; x; x = x.parent) if (x.inert) return true; return false; };
// What a viewer can reach: shown, not inert.
const usable = e => shown(e) && !blocked(e);

const section = el({ class: 's' }, null);
el({ class: 'img' }, section);
const open = el({ href: '#o0' }, section);
const nav = el({ href: '#s1' }, section);
const back = el({ href: 'javascript:if(history.state)history.back()' }, section);
const o0 = el({ id: 'o0', class: 'o', hidden: '', 'data-out': '' }, section);
const d0 = el({ class: 'd' }, o0);
o0.firstChild = d0;
el({ class: 'i i0' }, d0);
const close0 = el({ href: '#x' }, d0);
const more = el({ href: '#o1' }, d0);
const o1 = el({ id: 'o1', class: 'o', hidden: '' }, section);
const d1 = el({ class: 'd' }, o1);
o1.firstChild = d1;
const img1 = el({ class: 'i i1' }, d1);
const back1 = el({ href: 'javascript:if(history.state)history.back()' }, d1);
const ids = { o0, o1 };

const on = {};
let hashchange;
const click = e => on.click(e);
const location = { hash: '' };
const history = { state: null, replaceState() {} };
// Screen transitions are not played here: no screen is the shown one, so none starts.
const document = {
  body: { classList: { add() {}, remove() {} } },
  addEventListener: (type, f) => (on[type] = f),
  getElementById: id => ids[id],
  querySelector: () => null,
  querySelectorAll: sel => (sel === '.s>*' ? section.children : []),
};
const matchMedia = () => ({ matches: true });
new Function('document', 'location', 'history', 'addEventListener', 'matchMedia', js)(
  document, location, history, (_, f) => (hashchange = f), matchMedia);

// A click (or Enter on a focused link) reaches nothing that is inert.
const fire = target => {
  if (!usable(target)) return false;
  let prevented = false;
  click({ target, preventDefault: () => (prevented = true) });
  return prevented;
};
const key = k => on.keydown({ key: k, preventDefault() {} });
let failed = 0;
const check = (ok, what) => { console.log((ok ? 'ok   ' : 'FAIL ') + what); if (!ok) failed++; };

fire(open);
check(!o0.hidden, 'a click opens the overlay');
check(focused === d0, 'focus moves into the overlay');
check(!usable(nav) && !usable(open) && !usable(back), 'the screen under it can not be clicked, tabbed to or entered');
check(usable(close0) && usable(more), "the overlay's own links can");
fire(d0.children[0]);
check(!o0.hidden, 'a click on the overlay keeps it open');
fire(more);
check(!o1.hidden && focused === d1, 'a nested overlay opens and takes the focus');
check(!usable(close0) && !usable(nav), 'the overlay under it is out of reach too');
fire(o1);
check(!o1.hidden, 'without close-on-outside a click outside keeps it');
key('Escape');
check(!o1.hidden, 'and so does Escape');
fire(img1);
check(!o1.hidden, 'and so does a click on it');
check(fire(back1), "Back in an overlay doesn't leave the screen");
check(o1.hidden && !o0.hidden, 'Back closes the top overlay first');
check(focused === more && usable(close0), 'the overlay under it is usable again, focus back on the link that opened');
fire(o0);
check(o0.hidden, 'a click outside an overlay set so closes it');
check(focused === open && usable(nav) && usable(back), 'the screen is usable again, focus back on the link that opened');
fire(open);
key('Enter');
check(!o0.hidden, 'other keys leave it open');
key('Escape');
check(o0.hidden, 'Escape closes an overlay a click outside would close');
check(focused === open && usable(nav), 'Escape gives the screen and the focus back to the link that opened it');
fire(open);
fire(close0);
check(o0.hidden, 'Close overlay closes it');
fire(open);
fire(more);
hashchange();
check(o0.hidden && o1.hidden && usable(nav), 'changing screens closes them all');
process.exit(failed ? 1 : 0);
