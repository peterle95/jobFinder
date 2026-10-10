// Run with Node: node verify-design.cjs. No browser or dependencies required.
// Checks structure and real inline-script handlers with a small DOM substitute.
const fs = require('node:fs');
const vm = require('node:vm');
const assert = require('node:assert/strict');
const files = ['index.html', 'evaluation-start.html', 'requirements-review.html', 'match-breakdown.html', 'match-evidence.html'];
const voidTags = new Set(['meta', 'input', 'br', 'hr', 'img', 'link']);
class Element {
  constructor(tag) { this.tag=tag; this.children=[]; this.attrs={}; this.dataset={}; this.style={}; this.events={}; this.hidden=false; this.open=false; this.value=''; this.textContent=''; this.className=''; this.classList={toggle:()=>{}}; }
  append(...nodes) { this.children.push(...nodes); }
  setAttribute(key,value) { this.attrs[key]=value; if(key==='class')this.className=value; if(key==='id')this.id=value; if(key.startsWith('data-'))this.dataset[key.slice(5).replace(/-([a-z])/g,(_,c)=>c.toUpperCase())]=value; if(key==='disabled')this.disabled=true; }
  getAttribute(key) { return this.attrs[key]; }
  addEventListener(type,fn) { (this.events[type] ||= []).push(fn); }
  fire(type) { (this.events[type] || []).forEach(fn=>fn({target:this,preventDefault(){}})); }
  all() { return this.children.flatMap(n=>[n,...n.all()]); }
  querySelectorAll(selector) { return this.all().filter(n=>matches(n,selector)); }
  querySelector(selector) { return this.querySelectorAll(selector)[0]; }
}
function matches(n,s) {
  if(s.startsWith('#'))return n.id===s.slice(1);
  if(s.startsWith('.'))return n.className.split(' ').includes(s.slice(1));
  if(s.startsWith('['))return Object.hasOwn(n.attrs,s.slice(1,-1));
  if(s.includes('.')){const [tag,cls]=s.split('.');return n.tag===tag&&n.className.split(' ').includes(cls);}
  return n.tag===s;
}
function parse(html,file) {
  const root=new Element('document'), stack=[root];
  const markup=html.replace(/<(style|script)\b[^>]*>[\s\S]*?<\/\1>/g,'');
  for(const token of markup.matchAll(/<\/?([a-z][\w-]*)\b([^>]*)>/gi)){
    const tag=token[1].toLowerCase();
    if(token[0].startsWith('</')){assert.equal(stack.pop().tag,tag,file+' balanced '+tag);continue;}
    const el=new Element(tag);
    for(const a of token[2].matchAll(/([\w-]+)(?:="([^"]*)")?/g))el.setAttribute(a[1],a[2]||'');
    stack.at(-1).append(el);if(!voidTags.has(tag))stack.push(el);
  }
  assert.equal(stack.length,1,file+' closed tags');
  const ids=root.all().map(e=>e.id).filter(Boolean);
  assert.equal(new Set(ids).size,ids.length,file+' unique IDs');
  root.body=root.querySelector('body');return root;
}
const memory=new Map();
const storage={getItem:key=>memory.get(key)||null,setItem:(key,value)=>memory.set(key,value)};
function load(file,store=storage){
  const html=fs.readFileSync(file,'utf8');
  assert(!/\{\{|scrollIntoView|type="module"/.test(html),file+' no placeholders or forbidden bindings');
  assert(html.includes('focus-visible')&&html.includes('@media'),file+' focus and responsive rules');
  for(const link of html.matchAll(/href="([^"]+)"/g))assert(fs.existsSync(link[1]),file+' valid link '+link[1]);
  const document=parse(html,file);document.createElement=tag=>new Element(tag);
  const context=vm.createContext({document,localStorage:store,location:{href:''},console});
  for(const script of html.matchAll(/<script>([\s\S]*?)<\/script>/g))vm.runInContext(script[1],context,{filename:file});
  const odIds=document.all().map(n=>n.dataset.odId).filter(Boolean);
  assert.equal(new Set(odIds).size,odIds.length,file+' unique inspectable IDs');
  return context;
}
load('index.html');
const start=load('evaluation-start.html');
const posting=start.document.querySelector('#posting'),evaluate=start.document.querySelector('#evaluate');
posting.value='   ';posting.fire('input');assert.equal(evaluate.disabled,true);
start.document.querySelector('form.posting').fire('submit');assert.equal(start.location.href,'');
posting.value='A supplied job posting';posting.fire('input');assert.equal(evaluate.disabled,false);
start.document.querySelector('form.posting').fire('submit');assert.equal(start.location.href,'requirements-review.html');
const review=load('requirements-review.html');
assert.equal(review.document.querySelector('#questions').children.length,9);
const first=review.document.querySelector('#questions').children[0].children[1];
first.children[1].fire('click');assert.equal(review.document.querySelector('#progress').textContent,'1 of 9 reviewed');
assert.equal(first.children.filter(b=>b.getAttribute('aria-pressed')==='true').length,1);
const evidence=load('match-evidence.html');
assert.equal(evidence.document.querySelectorAll('[data-answer]')[1].getAttribute('aria-pressed'),'true');
evidence.document.querySelectorAll('[data-answer]')[0].fire('click');
assert.equal(JSON.parse(memory.get('jobfinder-review'))[0],0);
assert.equal(load('requirements-review.html').document.querySelector('#questions').children[0].children[1].children[0].getAttribute('aria-pressed'),'true');
const brokenStorage={getItem(){throw Error('blocked')},setItem(){throw Error('blocked')}};
const blocked=load('match-evidence.html',brokenStorage);blocked.document.querySelectorAll('[data-answer]')[2].fire('click');
assert(blocked.document.querySelector('#answer-status').textContent.includes('Storage unavailable'));
const breakdown=load('match-breakdown.html');
const rows=breakdown.document.querySelectorAll('.row');assert.equal(rows.length,6);
breakdown.document.querySelector('#expand').fire('click');assert(rows.every(r=>r.open));
breakdown.document.querySelector('#expand').fire('click');assert(rows.every(r=>!r.open));
const filters=breakdown.document.querySelectorAll('[data-filter]');filters[2].fire('click');
assert.equal(rows.filter(r=>!r.hidden).length,2);
breakdown.document.querySelector('#expand').fire('click');assert(rows.filter(r=>!r.hidden).every(r=>r.open));
assert(rows.filter(r=>r.hidden).every(r=>!r.open));filters[0].fire('click');assert(rows.every(r=>!r.hidden));
assert.equal(breakdown.document.querySelector('#expand').getAttribute('aria-expanded'),'false');
console.log('PASS: five HTML files; balanced tags, links, IDs, scripts, posting validation, shared saved answers, blocked-storage fallback, verdict filters, expand/collapse.');
