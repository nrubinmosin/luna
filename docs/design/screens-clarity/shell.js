/* The window around the screens: small parts, actions, drawing. The screens add to A (actions), P (panels) and D (dialogs). */
const $=(q,e=document)=>e.querySelector(q);
const esc=s=>String(s??'').replace(/[&<>"]/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}[c]));
let DB=fresh(),U={},A={},P={},D={},MENUS={};
const blank=()=>({panel:null,nc:null,dlg:null,menu:null,toast:null,open:false,acc:null,sec:'window',env:null,load:{}});

const btn=(t,a,c='',x='')=>`<button class="btn ${c}" data-a="${a}" ${x}>${t}</button>`;
const lk=(t,a,x='')=>`<button class="lk" data-a="${a}" ${x}>${t}</button>`;
const tick=(t,on,a,note='',x='')=>`<button class="ck" role="checkbox" aria-checked="${!!on}" data-a="${a}" ${x}><i class="cb ${on?'on':''}"></i>${t}${note?`<small>${note}</small>`:''}</button>`;
const seg=(o,cur,a)=>`<span class="seg">${o.map(([v,t,x])=>`<button class="btn ${v===cur?'on':''}" aria-pressed="${v===cur}" data-a="${a}:${v}" ${x||''}>${t}</button>`).join('')}</span>`;
const tog=(on,a,label,x='')=>`<button class="tog ${on?'on':''}" role="switch" aria-checked="${!!on}" aria-label="${label}" data-a="${a}" ${x}></button>`;
/* a menu is drawn in a layer of the window, so that a scrolling dialog does not cut it */
const menu=(id,face,rows,c='sel',al='left')=>{MENUS[id]={rows,al};return`<span class="dd ${U.menu===id?'open':''}"><button class="${c}" data-m="${id}" aria-haspopup="menu" aria-expanded="${U.menu===id}" data-a="menu:${id}">${face} <span class="car">▾</span></button></span>`};
const mi=(t,a,note='',x='')=>`<button class="mi" role="menuitem" data-a="${a}" ${x}>${t}${note?`<small>${note}</small>`:''}</button>`;
const alertx=(k,t,b='')=>`<div class="alert ${k}" role="${k==='err'?'alert':'status'}"><span class="grow">${t}</span>${b}</div>`;
const card=(h,body,right='')=>`<div class="card">${h?`<h3>${h}<span class="grow"></span>${right}</h3>`:''}${body}</div>`;
const hr=(t,d,c='')=>`<div class="hr"><div><span class="t">${t}</span>${d?`<div class="d">${d}</div>`:''}</div><div class="fx">${c}</div></div>`;
const dlg=(title,body,foot,c='',x='closedlg')=>`<div class="scrim ${U.nc?'up':''}"><div class="dlg ${c}" role="dialog" aria-label="${esc(title.replace(/<[^>]*>/g,''))}"><div class="dh"><b>${title}</b><span class="grow"></span>${btn('✕',x,'sq flat','aria-label="Close"')}</div><div class="db">${body}</div>${foot?`<div class="df">${foot}</div>`:''}</div></div>`;
const foot=(yes,a,c='on',x='',left='')=>`<span class="grow t2">${left}</span>${btn('Cancel','closedlg')}${btn(yes,a,c,x)}`;
const plural=(n,w)=>`${n} ${w}${n===1?'':'s'}`;
const and=l=>l.length<2?l.join(''):l.slice(0,-1).join(', ')+' and '+l[l.length-1];

const place=id=>DB.places.find(p=>p.id===id),acct=id=>DB.acc.find(a=>a.id===id);
const full=a=>`${CLI[a.cli].p}/${a.name}`,badge=a=>`<span class="badge ${CLI[a.cli].c}">${CLI[a.cli].n}</span>`;
const folderOf=a=>(a.at==='pc'?DB.root+'\\'+CLI[a.cli].dir+'\\':'~/.luna/accounts/'+CLI[a.cli].dir+'/')+a.name;
/* the limit that stops an account first */
const top1=a=>a.lim.reduce((m,l)=>!m||l.pct>m.pct?l:m,null);
const LIM={'5 hours':'5-hour limit','Week':'weekly limit','Week, Fable':'weekly Fable limit'},OF={'5 hours':'5 hours','Week':'week','Week, Fable':'week for Fable'};
const tone=p=>p>=90?'err':p>=70?'att':'';

Object.assign(A,{
 menu(id){U.menu=U.menu===id?null:id},closedlg(){U.dlg=null},untoast(){U.toast=null},
 say(...t){U.toast=t.join(':')},back(){U.open=false},
 panel(p){U.panel=p;U.open=false;U.nc=null;U.dlg=null},close(){U.panel=null},
 dlg(t,...r){U.dlg={t,r}},
});
function run(a){const i=a.split(':');if(i[0]!=='menu')U.menu=null;U.toast=null;A[i[0]](...i.slice(1))}

let last='';
function render(){
 const w=$('.win'),keep={};MENUS={};
 w.querySelectorAll('[data-sc]').forEach(e=>keep[e.dataset.sc]=e.scrollTop);
 const f=document.activeElement,fk=f&&f.dataset&&(f.dataset.k?`[data-k="${f.dataset.k}"]`:f.dataset.a?`[data-a="${CSS.escape(f.dataset.a)}"]`:'');
 const pos=f&&f.dataset&&f.dataset.k&&f.type!=='number'?f.selectionStart:null;
 const key=[U.panel,U.acc,U.sec,U.env,U.open,!!U.nc,U.dlg&&U.dlg.t].join();
 w.innerHTML=`<div class="wt"><b>Luna</b><span class="grow"></span>${btn('New chat','newchat','sm')}${menu('main','Menu',mi('Accounts','panel:accounts')+mi('Library','panel:library')+mi('Environments','panel:envs')+mi('Settings','panel:settings')+'<div class="sep"></div>'+mi('Clear board','say:As today.')+mi('Auto-tile','say:As today.'),'btn sm','right')}<span class="hide-s dim">— ▢ ✕</span></div>
 <div class="board two-panes"><div class="pane">Checkout tests</div><div class="pane">Fix the parser</div></div>
 <div class="sb"><span>2 working</span><span class="grow"></span>${btn('Power','say:The Power panel stays as it is.','sm hide-s')}</div>
 ${U.panel?P[U.panel]():''}${U.nc?newChat():''}${U.dlg?D[U.dlg.t](...(U.dlg.r||[])):''}
 ${U.toast?`<div class="toast" role="status" style="z-index:95"><span>${esc(U.toast)}</span>${btn('✕','untoast','sq flat','aria-label="Dismiss"')}</div>`:''}`;
 w.querySelectorAll('[data-sc]').forEach(e=>{if(keep[e.dataset.sc]!=null&&(key===last||e.dataset.sc.startsWith('list')))e.scrollTop=keep[e.dataset.sc]});
 const on=$('.two .it.on',w);if(on&&key!==last)on.scrollIntoView({block:'nearest'});
 last=key;
 if(fk){const e=w.querySelector(fk);if(e){e.focus({preventScroll:true});if(pos!=null)try{e.setSelectionRange(pos,pos)}catch(_){}}}
 if(U.menu&&MENUS[U.menu])pop(w,MENUS[U.menu]);
 w.querySelectorAll('.it b,.it span,.ln2 .e').forEach(e=>{if(e.scrollWidth>e.clientWidth+1)e.title=e.textContent});
}
function pop(w,m){
 const at=$(`[data-m="${CSS.escape(U.menu)}"]`,w);if(!at)return;
 w.insertAdjacentHTML('beforeend',`<div class="dd open pop"><div class="menu" role="menu">${m.rows}</div></div>`);
 const e=$('.pop',w),b=w.getBoundingClientRect(),r=at.getBoundingClientRect(),h=e.offsetHeight,wd=e.offsetWidth;
 const dn=b.bottom-r.bottom-10,up=r.top-b.top-10,below=h<=dn||dn>=up;
 const y=below?r.bottom-b.top+4:Math.max(6,r.top-b.top-4-h),max=below?dn:up;
 if(h>max)$('.menu',e).style.maxHeight=max+'px';
 e.style.top=(below||h<=up?y:6)+'px';
 e.style.left=Math.max(6,Math.min(m.al==='right'?r.right-b.left-wd:r.left-b.left,b.width-wd-6))+'px';
}
document.addEventListener('click',e=>{const t=e.target.closest('[data-a]');if(t&&!t.disabled){run(t.dataset.a);render()}else if(U.menu&&!e.target.closest('.menu')){U.menu=null;render()}});
document.addEventListener('input',e=>{const k=e.target.dataset.k;if(k&&IN[k]){IN[k](e.target.value);render()}});
document.addEventListener('keydown',e=>{
 if(e.key==='Escape'){if(U.menu)U.menu=null;else if(U.dlg)U.dlg=null;else if(U.nc)U.nc=null;else if(U.toast)U.toast=null;else if(U.panel)U.panel=null;else return;render()}
 if(e.key==='Enter'&&e.target.tagName==='INPUT'){const b=$('.win .dlg:last-of-type .btn.on:not([disabled])');const all=document.querySelectorAll('.win .df .btn.on:not([disabled])');const y=all[all.length-1]||b;if(y){run(y.dataset.a);render()}}});
const IN={};
