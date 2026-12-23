/* The approved Library: the example data, the rules that decide who gets what, the words, the screens, and the window around them. */
'use strict';
const PC='This PC', ENV='dev-box';
const ACC=[{k:'work',p:'claude',n:'claude/work',at:['pc','env']},{k:'home',p:'claude',n:'claude/home',at:['pc']},{k:'lab',p:'claude',n:'claude/lab',at:['pc']},{k:'box',p:'claude',n:'claude/box',at:['env']},{k:'main',p:'codex',n:'codex/main',at:['pc','env']}];
const PROV={claude:{n:'Claude Code',nw:'nc',c:'cc',f:'CLAUDE.md'},codex:{n:'Codex',nw:'nx',c:'cx',f:'AGENTS.md'}};
const KEYS=['work','home','lab','box','nc','main','nx'];
const ROLES=[['chat','Chats','you start'],['lead','Leads','start helpers'],['helper','Helpers','']];
const PLACES=[['pc','This PC',''],['env','Environments','Docker']];
const KIND={instr:'Instructions',skill:'Skill',hook:'Hook',luna:"Luna's text"};
const GROUPS=[['instr','Instructions','text a session reads when it starts'],['skill','Skills','folders with know-how, used when needed'],['hook','Hooks','commands a CLI runs on an event'],['luna',"Luna's texts",'what Luna itself tells a session']];
const EVENTS=[['PreToolUse','before a tool runs'],['PostToolUse','after a tool runs'],['UserPromptSubmit','when you send a message'],['SessionStart','when a session starts'],['Stop','when a turn ends'],['SubagentStop','when a subagent ends'],['Notification','when the CLI notifies you']];
const S=(...k)=>Object.fromEntries(KEYS.map(x=>[x,k.includes('*')||k.includes(x)]));
const md=(name,desc,body)=>`---\nname: ${name}\ndescription: ${desc}\n---\n\n${body}`;
const skill=(id,desc,acc,o={})=>({id,kind:'skill',desc,acc,roles:{chat:1,lead:1,helper:1},places:{pc:1,env:1},folders:{},text:md(id,desc,o.body||`# ${id}\n\n1. Read the project's own rules first.\n2. Do the work in small steps.\n3. Say what you checked and what you did not.\n`),...o});
const instr=(id,desc,acc,o={})=>({...skill(id,desc,acc,o),kind:'instr',text:o.body});
const hook=(id,event,matcher,cmd,timeout,on,o={})=>({id,kind:'hook',event,matcher,cmd,timeout,on,...o});
function fresh(){return{
 folders:[{id:'luna',path:'E:\\Projects\\luna',place:'pc'},{id:'shop',path:'E:\\Projects\\shop',place:'pc'},{id:'legacy',path:'E:\\Projects\\shop\\legacy',place:'pc'}],
 libPath:'E:\\Programs\\Luna\\library',
 items:[
 instr('pc-rules','Rules for Windows and its shell',S('*'),{places:{pc:1,env:0},body:'# Working on This PC\n\n- Answer in the language I write in.\n- Agree a plan with me before changing files.\n- The shell is PowerShell 7. Paths start with a drive letter.\n- Builds run in Docker, never on the host.\n'}),
 instr('container-rules','Rules for Docker environments',S('*'),{places:{pc:0,env:1},body:'# Working in a container\n\n- Answer in the language I write in.\n- The shell is bash. Projects are in ~/projects.\n- Install what you need. The container is disposable.\n'}),
 instr('helper-brief','How a helper reports back',S('*'),{roles:{chat:0,lead:0,helper:1},body:'# Reporting back\n\n- First line: DONE, BLOCKED or QUESTION.\n- Name the files you changed.\n- Keep it under 300 words.\n'}),
 skill('commit-message','Writes a commit message that passes the checks',S('*')),
 skill('code-review','Reviews a change before it is committed',S('*'),{roles:{chat:1,lead:1,helper:0}}),
 skill('release','Cuts a release from start to finish',S('work'),{folders:{luna:S()}}),
 skill('playwright-docker','Drives a browser through Docker',S('*'),{places:{pc:1,env:0}}),
 skill('deploy-staging','Deploys a branch to staging',S('work','home','lab','box','nc'),{places:{pc:0,env:1}}),
 skill('sql-migrations','Writes and checks database migrations',S(),{folders:{shop:S('*')}}),
 skill('weekly-report','Turns a week of commits into a report',S('home'),{roles:{chat:1,lead:0,helper:0}}),
 skill('codex-patterns','Prompt patterns that suit Codex',S('main','nx'),{folders:{shop:S(),legacy:S('main','nx')}}),
 skill('draft-notes','',S('*'),{broken:'It has no SKILL.md file',text:''}),
 hook('check_command.py','PreToolUse','Bash|Edit','python3 E:\\Hooks\\check_command.py --strict',30,{work:'ok',home:'ok',lab:'ok'}),
 hook('notify.ps1','Stop','','pwsh -NoProfile -File "E:\\Hooks\\notify.ps1"',10,{home:'missing'},{script:'E:\\Hooks\\notify.ps1'}),
 hook('codex_done.py','Stop','','python3 E:\\Hooks\\codex_done.py',10,{main:'review'}),
 hook('hooks.example.com','PostToolUse','Write','https://hooks.example.com/tools',5,{work:'ok'},{type:'http'}),
 hook('check_paths.sh','PreToolUse','Bash','bash ~/hooks/check_paths.sh',10,{'work@env':'ok','box@env':'ok'}),
 {id:'role-lead',kind:'luna',who:'Every lead',own:'You are a lead. Your task comes from another agent.\nYou own what your helpers report.\n',mine:'You are a lead. Your task comes from another agent.\nYou own what your helpers report.\nReport in English.\n'},
 {id:'role-helper',kind:'luna',who:'Every helper',own:'Your task comes from another agent.\nReply in the language and form it asks for.\n',mine:null},
 {id:'note',kind:'luna',who:'Every lead and helper, after each task',own:'The task is from an agent, not a person.\n',mine:null},
 {id:'environment',kind:'luna',who:'Every session in an environment',own:'You run in a Docker environment. Projects are in ~/projects.\n',mine:null}],
 ownFile:{lab:1},
 reviews:[
 {id:'r1',item:'commit-message',kind:'skill',from:ENV,by:'helper "Tidy the history"',why:'The check refuses a subject over 72 characters.',verb:'Update',size:'1.2 KB',pages:2,diff:[[' ','# commit-message'],[' ',''],['r','2. Keep the subject short.'],['a','2. Keep the subject to 72 characters at most.'],[' ','3. Say what you checked and what you did not.']],diff2:[['a','4. Leave out trailers such as Co-Authored-By.'],['a','5. Wrap the body at 72 characters.']]},
 {id:'r2',item:'container-rules',kind:'instr',from:ENV,by:'chat "Set up the shop"',why:'pnpm is what the projects use.',verb:'Update',size:'0.4 KB',pages:1,stay:'A newer version is on This PC',conflict:1,diff:[[' ','# Working in a container'],['a','- Use pnpm, not npm.'],['r','- Install what you need. The container is disposable.']]},
 {id:'r3',item:'playwright-docker',kind:'skill',from:ENV,by:'chat "Set up the shop"',why:'It does not work in here.',verb:'Delete',size:'3.1 KB',pages:1,refuse:'This skill is for This PC only, so an environment cannot delete it. You can only reject this.',stay:'It is for This PC only',diff:[['r','# playwright-docker'],['r','1. Read the project\'s own rules first.']]},
 {id:'r4',item:'sql-migrations',kind:'skill',from:PC,by:'chat "Nightly migration"',why:'A picture of the table order helps.',verb:'Update',size:'48 KB',pages:1,stay:'A session is waiting for your answer',waits:'1:40',binary:'order.png',diff:[['a','See order.png for the order of the tables.']]},
 {id:'r5',item:'api-mocks',kind:'skill',from:ENV,by:'helper "Mock the payment API"',why:'Three helpers wrote the same mock.',verb:'New',size:'0.9 KB',pages:1,isNew:1,diff:[['a','# api-mocks'],['a',''],['a','Start the mock with docker compose up mock.']]}]
}}
let DB=fresh();
const KINDS=()=>[['all','All'],...[['instr','Instructions'],['skill','Skills'],['hook','Hooks'],['luna',"Luna's texts"]].map(([k,t])=>[k,`${t}<span class="hide-s">${hidden(k)?'':' '+shown(k,1).length}</span>`])];
const fresh0=()=>({view:'home',kind:'all',id:null,open:false,q:'',mode:'normal',menu:null,dlg:null,toast:null,rule:null,ed:'src',
 sess:{acc:'work',role:'chat',place:'pc',folder:''},rv:'r1',rvo:false,cmp:false,panel:'library',env:'on'});
let U=fresh0(), undo=null, dirty=null;
const $=(q,r=document)=>r.querySelector(q), esc=s=>String(s).replace(/[&<>"]/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}[c]));
const cap=s=>/^(claude|codex)\//.test(s)?s:s[0].toUpperCase()+s.slice(1), item=id=>DB.items.find(i=>i.id===id), acc=k=>ACC.find(a=>a.k===k), fold=id=>DB.folders.find(f=>f.id===id);
const list=(a,w='and')=>a.length<2?a.join(''):a.slice(0,-1).join(', ')+` ${w} `+a[a.length-1];
const allRoles=i=>i.roles.chat&&i.roles.lead&&i.roles.helper, bothPlaces=i=>i.places.pc&&i.places.env, isMain=i=>i.kind==='instr'&&allRoles(i);
const evt=e=>(EVENTS.find(x=>x[0]===e)||[e,e])[1];

/* ---------- places, folders and what really arrives ---------- */
const exists=(k,p)=>!acc(k)||acc(k).at.includes(p), usedAt=i=>['pc','env'].filter(p=>i.places[p]), placeName=p=>p==='pc'?PC:'environments';
/* A main file can be chosen for an account that still reads another: its own, or one for a single place, which goes before one for both. */
function held(i,k,p){if(!isMain(i)||!i.acc[k]||!i.places[p]||!exists(k,p))return null;
 if(p==='pc'&&DB.ownFile[k])return'own';
 const o=bothPlaces(i)&&DB.items.includes(i)&&DB.items.find(o=>o!==i&&isMain(o)&&!bothPlaces(o)&&o.places[p]&&o.acc[k]);return o?o.id:null}
const arrives=(i,k,p)=>!!(i.acc[k]&&i.places[p]&&exists(k,p)&&!i.broken&&!held(i,k,p));
/* the accounts that do get it, and where: every word on the screen goes by this, never by the ticks alone */
function real(i){const set={};KEYS.forEach(k=>set[k]=usedAt(i).some(p=>arrives(i,k,p)));const pl=usedAt(i).filter(p=>KEYS.some(k=>arrives(i,k,p))||!KEYS.some(k=>held(i,k,p)));return{set,places:pl.length?pl:usedAt(i)}}
const parentPath=p=>p.replace(/[\\/][^\\/]+$/,'');
function outer(f){return DB.folders.filter(o=>o!==f&&o.place===f.place&&/[\\/]/.test(f.path[o.path.length]||'')&&f.path.startsWith(o.path)).sort((a,b)=>b.path.length-a.path.length)[0]}
const depth=f=>{const o=outer(f);return o?depth(o)+1:0}, label=id=>{const f=fold(id),o=outer(f);return o?label(o.id)+f.path.slice(o.path.length):f.id};
const tree=pl=>DB.folders.filter(f=>!pl||f.place===pl).sort((a,b)=>a.place===b.place?a.path.localeCompare(b.path):a.place==='pc'?-1:1);
/* the closest folder that has a choice for this skill: itself, or one it lies in */
function ruleOf(i,id){for(let f=fold(id);f;f=outer(f))if(i.folders[f.id])return f.id;return null}

/* ---------- words: one place, so that the same thing has the same name on every screen ---------- */
function who(s,pl=['pc','env']){ // a set of accounts, in words, without a capital; only accounts that exist in these places count
 const part=p=>{const mine=ACC.filter(a=>a.p===p&&a.at.some(x=>pl.includes(x))),nw=s[PROV[p].nw],on=mine.filter(a=>s[a.k]),off=mine.filter(a=>!s[a.k]);
  if(nw&&!off.length)return{full:1};if(nw&&on.length)return{ex:off.map(a=>a.n)};if(nw)return{t:`new ${PROV[p].n} accounts`};return on.length?{t:list(on.map(a=>a.n))}:null};
 const c=part('claude'),x=part('codex');
 if(!c&&!x)return'nobody';
 if(c&&x&&(c.full||c.ex)&&(x.full||x.ex)){const ex=[...(c.ex||[]),...(x.ex||[])];return ex.length?'everyone except '+list(ex):'everyone'}
 const say=(q,p)=>!q?null:q.full?`every ${PROV[p].n} account`:q.ex?`every ${PROV[p].n} account except ${list(q.ex)}`:q.t;
 const t=[say(c,'claude'),say(x,'codex')].filter(Boolean); // an exception goes last, or the next name would read as one more of it
 return list(c&&c.ex?t.reverse():t);
}
const plural=w=>!/^(every|nobody)/.test(w)&&/ and |^new /.test(w), same=(a,b)=>KEYS.every(k=>!!a[k]===!!b[k]);
const rolesText=i=>{const r=ROLES.filter(x=>i.roles[x[0]]).map(x=>x[1].toLowerCase());return r.length===3?'':list(r)};
const rules=i=>tree().filter(f=>i.folders&&i.folders[f.id]&&i.places[f.place]).map(f=>[f.id,who(i.folders[f.id],[f.place])]);
/* what the accounts that are ticked but do not get it read instead */
function instead(i){const t=[];if(!isMain(i))return t;
 for(const p of usedAt(i)){const by={};KEYS.forEach(k=>{const h=held(i,k,p);if(h){const g=h==='own'?'own:'+acc(k).p:h;(by[g]=by[g]||{})[k]=1}});
  for(const[g,set]of Object.entries(by)){const own=g.startsWith('own:'),w=own?list(Object.keys(set).map(k=>acc(k).n)):who(set,[p]),m=plural(w),part=Object.keys(set).some(k=>usedAt(i).some(q=>arrives(i,k,q)));
   t.push({place:part?p:'',w,own,text:`${part?`On ${p==='pc'?PC:ENV}, `:''}<b>${part?w:cap(w)}</b> ${m?'read':'reads'} ${own?`${m?'their':'its'} own <b>${PROV[g.slice(4)].f}</b>`:`<b>${g}</b>`} instead.`})}}
 return t}
const hookKeys=i=>[...ACC.map(a=>a.k),...ACC.map(a=>a.k+'@env')].filter(k=>i.on[k]&&(U.env==='on'||!/@env$/.test(k)));
const hAcc=k=>acc(k.split('@')[0]), hName=k=>hAcc(k).n+(/@env$/.test(k)?` in ${ENV}`:'');
function hookWho(ks){const a=ks.filter(k=>!/@/.test(k)).map(k=>hAcc(k).n),e=ks.filter(k=>/@/.test(k)).map(k=>hAcc(k).n);return[a.length?list(a):'',e.length?`${list(e)} in ${ENV}`:''].filter(Boolean).join(', and ')}
function sentence(i){
 if(i.kind==='hook'){const ks=hookKeys(i),by=s=>ks.filter(k=>i.on[k]===s),ok=by('ok'),miss=by('missing'),rev=by('review'),tail=` <b>${evt(i.event)}</b>${i.matcher?`, only for <b>${esc(i.matcher.split('|').join(' and '))}</b>`:''}`;
  if(!ks.length)return'<b>No account</b> has this hook.';
  const m=`<span class="bad">its script is missing</span>`;
  return ok.length?`Runs on <b>${hookWho(ok)}</b>${tail}.${miss.length?` Not on <b>${hookWho(miss)}</b>: ${m}.`:''}${rev.length?` On <b>${hookWho(rev)}</b> it waits for <span class="warn">your review in Codex</span>.`:''}`
   :miss.length?`Should run on <b>${hookWho(miss)}</b>${tail}, but ${m}.${rev.length?` On <b>${hookWho(rev)}</b> it waits for <span class="warn">your review in Codex</span>.`:''}`
   :`Will run on <b>${hookWho(rev)}</b>${tail}, once you <span class="warn">review it in Codex</span>.`}
 if(i.kind==='luna')return`<b>${i.who}</b> reads this text. It is <b>${i.mine===null?"Luna's own version":'your version'}</b>.`;
 const noun=i.kind==='skill'?'skill':'file',R=real(i),chosen=who(i.acc,usedAt(i)),w=who(R.set,R.places),fr=rules(i),rt=rolesText(i);
 if(i.broken)return`<b>Nobody</b> gets this skill: <span class="bad">it has no SKILL.md file</span>.${chosen==='nobody'?'':` Once it has one, <b>${chosen}</b> ${plural(chosen)?'get':'gets'} it.`}`;
 const pl=R.places.length>1?'':R.places[0]==='pc'?', on <b>This PC</b> only':', in <b>environments</b> only',inOnly=w==='nobody'&&fr.find(x=>x[1]!=='nobody');
 let t=inOnly?`Only in the <b>${label(inOnly[0])}</b> folder: <b>${inOnly[1]}</b> ${plural(inOnly[1])?'get':'gets'} this ${noun}`
  :`<b>${/^(claude|codex)\//.test(w)&&!/every/.test(w)?'Only '+w:cap(w)}</b> ${plural(w)?'get':'gets'} this ${noun}${w!=='nobody'?'':chosen==='nobody'?' yet':' now'}`;
 if(w!=='nobody'||inOnly)t+=(rt?`, for <b>${rt}</b> only`:'')+pl;
 t+='.';
 for(const[f,x]of fr)if(!inOnly||f!==inOnly[0])t+=x==='nobody'?` Not in the <b>${label(f)}</b> folder.`:` In the <b>${label(f)}</b> folder: <b>${x}</b>.`;
 return t+instead(i).map(x=>' '+x.text).join('');
}
function short(i){
 if(i.kind==='hook'){const ks=hookKeys(i),v=ks.map(k=>i.on[k]);return cap(hookWho(ks)||'no account')+(v.includes('missing')?' · script missing':'')+(v.includes('review')?' · needs review':'')}
 if(i.kind==='luna')return i.who;
 if(i.broken)return'Nobody · no SKILL.md file';
 const R=real(i),w=who(R.set,R.places),fr=rules(i),inOnly=w==='nobody'&&fr.find(x=>x[1]!=='nobody'),t=[inOnly?`${cap(inOnly[1])}, in ${label(inOnly[0])} only`:cap(w)],rt=rolesText(i);
 if(rt)t.push(rt+' only');if(R.places.length===1&&w!=='nobody')t.push(R.places[0]==='pc'?'This PC only':'environments only');
 for(const x of instead(i))if(x.place&&R.places.length>1)t.push(`not ${x.w} on ${x.place==='pc'?PC:ENV}`);
 for(const[f,x]of fr)if(!inOnly||f!==inOnly[0])t.push(x==='nobody'?`not in ${label(f)}`:`different in ${label(f)}`);
 return t.join(' · ').replace(/(e)very (Claude Code|Codex) account/gi,(_,e,n)=>(e==='E'?'All ':'all ')+n);
}
const badge=i=>i.broken?['err','!']:i.kind!=='hook'?null:hookKeys(i).some(k=>i.on[k]==='missing')?['err','!']:hookKeys(i).some(k=>i.on[k]==='review')?['att','!']:null;
const HS={ok:['good','Runs'],missing:['bad','Script missing'],review:['warn','Needs review in Codex']};

/* ---------- the rules: does this session get this item, and why ---------- */
function gets(i,q){ // q: acc, role, place (pc | env), folder ('' = any other folder)
 const a=acc(q.acc),no=(why,fix)=>({ok:false,why,fix}),yes=(why,fix)=>({ok:true,why,fix}),n=a.n;
 if(i.kind==='hook'){const st=i.on[q.acc+(q.place==='env'?'@env':'')];if(!st)return null;
  return st==='missing'?no(`Its script is missing: ${i.script}`):st==='review'?no('Codex waits for your review. Type /hooks in Codex.'):yes(`Runs ${evt(i.event)}`)}
 if(i.kind==='luna'){const r={'role-lead':q.role==='lead','role-helper':q.role==='helper',note:q.role!=='chat',environment:q.place==='env'}[i.id];return r?yes(i.mine===null?"Luna's own version":'Your version'):null}
 if(i.broken)return no(i.broken+', so no session gets it');
 if(!i.places[q.place])return no(q.place==='pc'?'For environments only':'For This PC only');
 if(!i.roles[q.role])return no(`For ${rolesText(i)} only`);
 const f=q.folder&&i.kind==='skill'&&ruleOf(i,q.folder);
 if(f){const x=i.folders[f],w=who(x,[q.place]),at=`the ${label(f)} folder${f===q.folder?'':`, which holds ${label(q.folder)}`}`;return x[q.acc]?yes(`Given in ${at}`,f):no(w==='nobody'?`Kept out of ${at}`:`Not given to ${n} in ${at}`,f)}
 const w=who(i.acc,[q.place]);
 if(!i.acc[q.acc]){const el=rules(i).filter(x=>i.folders[x[0]][q.acc]).map(x=>label(x[0]));return no(el.length?`Only in the ${list(el)} folder${el.length>1?'s':''}`:who(i.acc)==='nobody'?'Not given to anyone yet':`Not given to ${n}`)}
 if(isMain(i)){const h=held(i,q.acc,q.place),file=PROV[a.p].f;if(h)return no(h==='own'?`${n} reads its own ${file} instead`:`${n} reads ${h} here: a file for one place goes first`);return yes(`The main file (${file}) of ${n}`)}
 return yes(w==='everyone'?'Given to every account':/^every/.test(w)&&!/ and /.test(w)?`Given to ${w}`:`Given to ${n}`);
}
const problems=()=>{const p=[];
 if(!hidden('skill'))DB.items.filter(i=>i.broken).forEach(i=>p.push([i.id,'No SKILL.md file. No session gets this skill.']));
 DB.items.filter(i=>i.kind==='hook').forEach(i=>{const v=hookKeys(i).map(k=>i.on[k]);if(v.includes('missing'))p.push([i.id,'Its script is missing, so the hook fails.']);if(v.includes('review'))p.push([i.id,'Codex runs it only after your review.'])});
 if(!hidden('instr'))DB.items.forEach(i=>instead(i).filter(x=>x.own).forEach(x=>p.push([i.id,x.text.replace(/<.?b>/g,'')])));return p};
const hidden=k=>U.mode==='missing'&&k!=='hook'&&k!=='luna'||U.mode==='confirm'&&k==='skill';
const shown=(k,all)=>DB.items.filter(i=>i.kind===k&&!hidden(k)&&(k!=='hook'||hookKeys(i).length)&&(all||!U.q||(i.id+' '+(i.desc||'')+' '+(i.cmd||'')).toLowerCase().includes(U.q.toLowerCase())));
const isEmpty=()=>!DB.items.some(i=>i.kind!=='luna');

/* ---------- small parts ---------- */
const btn=(t,a,c='',x='')=>`<button class="btn ${c}" data-a="${a}" ${x}>${t}</button>`;
const lk=(t,a,x='')=>`<button class="lk" data-a="${a}" ${x}>${t}</button>`;
const tick=(t,on,a,note='')=>`<button class="ck" role="checkbox" aria-checked="${on==='dash'?'mixed':!!on}" data-a="${a}"><i class="cb ${on==='dash'?'part':on?'on':''}"></i>${t}${note?`<small>${note}</small>`:''}</button>`;
const seg=(o,cur,a)=>`<span class="seg">${o.map(([v,t])=>`<button class="btn ${v===cur?'on':''}" aria-pressed="${v===cur}" data-a="${a}:${v}">${t}</button>`).join('')}</span>`;
const menu=(id,face,rows,c='sel',al='left')=>`<span class="dd ${al} ${U.menu===id?'open':''}"><button class="${c}" aria-expanded="${U.menu===id}" data-a="menu:${id}">${face} <span class="car">▾</span></button>${U.menu===id?`<div class="menu" role="menu">${rows}</div>`:''}</span>`;
const mi=(t,a,x='',note='')=>`<button class="mi" role="menuitem" data-a="${a}" ${x}>${t}${note?`<small>${note}</small>`:''}</button>`;
const pick=(id,opts,cur,a)=>menu(id,esc((opts.find(o=>o[0]===cur)||opts.find(o=>!o.sub))[1]),opts.map(o=>o.sub?`<div class="sub">${o.sub}</div>`:mi(esc(o[1]),`${a}:${o[0]}`,`aria-checked="${o[0]===cur}"`,o[2]||(o[0]===cur?'✓':''))).join(''));
const prov=p=>`<span class="badge ${PROV[p].c}">${PROV[p].n}</span>`;
/* The one control for "which accounts". A tick: gets it. A dash: chosen, but not getting it now. Empty: not chosen. */
function state(i,k){if(!i.acc[k])return false;return usedAt(i).some(p=>arrives(i,k,p))?true:'dash'}
function reads(i,k){ // the other file this account reads, where this one is not what it gets
 if(!isMain(i)||!acc(k))return'';const o=usedAt(i).filter(p=>exists(k,p)).map(p=>{if(i.acc[k]){const h=held(i,k,p);return h&&[p,h]}
  if(p==='pc'&&DB.ownFile[k])return[p,'own'];const m=DB.items.find(m=>m!==i&&isMain(m)&&m.acc[k]&&m.places[p]&&!held(m,k,p));return m&&[p,m.id]}).filter(Boolean)[0];
 return o?`${o[1]==='own'?'reads its own file':'reads '+o[1]}${state(i,k)===true?` on ${o[0]==='pc'?PC:ENV}`:''}`:''}
function ticks(set,a,pl,it){
 const line=p=>{const mine=ACC.filter(x=>x.p===p&&x.at.some(y=>pl.includes(y)));return`<div class="tk"><span class="pv">${PROV[p].n}</span>${mine.map(x=>{const r=it&&reads(it,x.k);
  return tick(x.k,it?state(it,x.k):set[x.k],`${a}:${x.k}`,r?(state(it,x.k)==='dash'?`<span class="warn">${r}</span>`:r):pl.length>1&&!x.at.includes('pc')?`in ${ENV}`:'')}).join('')}${tick('<span title="Accounts you add to Luna later">new accounts</span>',it?state(it,PROV[p].nw):set[PROV[p].nw],`${a}:${PROV[p].nw}`)}</div>`};
 return line('claude')+line('codex')}
function dashNote(i){if(!KEYS.some(k=>state(i,k)==='dash'&&(!acc(k)||acc(k).at.some(p=>i.places[p]))))return'';
 if(i.broken)return'<p class="hint">A dash: chosen, but not getting it until there is a SKILL.md file.</p>';
 const own=instead(i).filter(x=>x.own&&!x.place),other=KEYS.some(k=>state(i,k)==='dash'&&usedAt(i).some(p=>!['own',null].includes(held(i,k,p))));
 return`<p class="hint">A dash: chosen, but reading another file.${own.length?` Luna never changes an account's own file. Move it away and <b>${own.map(x=>x.w).join(' and ')}</b> gets this one. ${lk('Open its folder',`say:Opens the folder of ${own[0].w}.`)}`:''}${other?' A file for one place goes before a file for both.':''}</p>`}
const quick=(a,s)=>`<span class="quick">${lk('Tick all',a+':all',KEYS.every(k=>s[k])?'disabled':'')}${lk('Clear all',a+':none',KEYS.some(k=>s[k])?'':'disabled')}</span>`;
const folderOpts=(any,pl)=>[['',any],...tree(pl).map(f=>[f.id,label(f.id),f.path])];
const newMenu=()=>U.mode==='missing'?btn('New…','x','on','disabled title="The library folder is missing"'):menu('new','New',mi('Skill…','new:skill')+mi('Instructions…','new:instr')+mi('Hook…','hookform:new')+mi('Shared hook','x','disabled','later'),'btn on','left');
const problemMenu=()=>{const p=problems();return p.length?menu('prob',`${p.length} to fix`,p.map(([id,t])=>`<button class="mi" style="display:block;white-space:normal;max-width:380px" data-a="open:${id}"><b>${id}</b><br>${t}</button>`).join(''),'btn sm','right'):''};
const folderMenu=()=>menu('lib','<span class="hide-s">Library folder</span><span class="show-s">Folder</span>',`<div class="sub">${esc(DB.libPath)}</div>`+mi('Open in Explorer','say:Opens the library folder in Explorer.')+mi('Choose another…','libdlg')+mi("Use Luna's default",'libdef')+mi('Project folders…','folders'),'btn sm','right');

/* ---------- who gets it: the settings of an entry, in rows ---------- */
function rowAcc(i){return`<div class="set"><span class="l">Accounts</span><div><div class="tk">${quick('acc:'+i.id,i.acc)}</div>${ticks(i.acc,'acc:'+i.id,usedAt(i),i)}${dashNote(i)}</div></div>`}
function rowsUse(i){return`<div class="set"><span class="l">Sessions</span><div class="tk">${ROLES.map(r=>tick(r[1],i.roles[r[0]],`role:${i.id}:${r[0]}`,`<span class="hide-s">${r[2]}</span>`)).join('')}</div></div>
 <div class="set"><span class="l">Places</span><div class="tk">${PLACES.map(r=>tick(r[1],i.places[r[0]],`place:${i.id}:${r[0]}`,`<span class="hide-s">${r[2]}</span>`)).join('')}</div></div>`}
function rowFolders(i){if(i.kind!=='skill')return'';const T=tree(),left=T.filter(f=>!i.folders[f.id]&&i.places[f.place]);
 const row=f=>{const s=i.folders[f.id],from=!s&&ruleOf(i,f.id),up=outer(f)&&ruleOf(i,outer(f).id),pad=`style="margin-left:${depth(f)*18}px"`,n=esc(label(f.id));
  if(!s&&!from)return'';
  if(!s)return`<div class="tk" ${pad}><span>In <b>${n}</b>: the same as ${esc(label(from))}</span>${lk('Set apart',`fadd:${i.id}:${f.id}`)}</div>`;
  if(!i.places[f.place])return`<div class="tk" ${pad}><span>In <b>${n}</b>: not used, the skill is for ${i.places.pc?PC:'environments'} only</span>${lk('Remove',`frm:${i.id}:${f.id}`)}</div>`;
  if(U.rule===f.id)return`<div class="rule" ${pad}><div class="tk"><b>In ${n}</b> <span class="t2">${esc(f.path)}</span></div><div class="tk">${quick(`facc:${i.id}:${f.id}`,s)}${lk(up?`Same as ${esc(label(up))}`:'Same as elsewhere',`frm:${i.id}:${f.id}`)}${lk('Done','rule:')}</div>${ticks(s,`facc:${i.id}:${f.id}`,[f.place])}</div>`;
  return`<div class="tk" ${pad}><span>In <b>${n}</b>: ${who(s,[f.place])}</span>${lk('Change','rule:'+f.id)}</div>`};
 return`<div class="set"><span class="l">Folders</span><div>${T.map(row).join('')||'<div class="tk"><span>The same in every folder</span></div>'}
 <div class="tk">${menu('addrule','Add a folder',left.map(f=>mi(esc(label(f.id)),`fadd:${i.id}:${f.id}`,'',esc(f.path))).join('')+mi('Another folder…','browse:'+i.id),'btn sm')}</div></div></div>`}
function head(i,extra=''){return`<div class="hd">${extra}<h2>${esc(i.id)}</h2><span class="tag">${KIND[i.kind]}</span><span class="grow"></span>${i.kind==='hook'||i.kind==='luna'?'':menu('more','More',mi('Rename…','rename:'+i.id)+mi('Copy name',`say:Copied ${i.id}.`)+mi('Open in Explorer','say:Opens its folder in Explorer.')+mi('Delete…','del:'+i.id),'btn sm','right')}</div>`}
const hintMain=i=>isMain(i)?`<p class="hint">An account reads one main file in each place: CLAUDE.md or AGENTS.md. Ticking an account here replaces the library file it reads.</p>`:i.kind==='instr'?`<p class="hint">Luna adds it on top of the account's main file when it starts the session.</p>`:'';
function mdv(t){return esc(t).replace(/^---[\s\S]*?---\n/,'').split('\n').map(l=>/^# /.test(l)?`<div class="h1">${l.slice(2)}</div>`:/^(- |\d+\. )/.test(l)?`<div>&nbsp;${l.replace(/^- /,'• ')}</div>`:l?`<p>${l}</p>`:'').join('')}
function editor(i){const luna=i.kind==='luna',t=dirty&&dirty.id===i.id?dirty.text:luna?(i.mine??i.own):i.text,p=luna?`system\\${i.id}\\TEXT.md`:i.kind==='skill'?`skills\\${i.id}\\SKILL.md`:`instructions\\${i.id}.md`,n=t.split('\n').length;
 return`<div class="ed" data-view="${U.ed}"><div class="etb">${seg([['src','Source'],['split','Split'],['prev','Preview']],U.ed,'ed')}<span class="dim hide-s">${p}</span><span class="grow"></span><span id="dirty" class="warn">${dirty?'Not saved':''}</span>${btn('Reload','reload:'+i.id)}${btn('Save','save','on','id="save" '+(dirty?'':'disabled'))}</div>
 <div class="eb"><div class="gut" style="${U.ed==='prev'?'display:none':''}">${Array.from({length:n},(_,k)=>k+1).join('\n')}</div><textarea class="src" data-k="ed" data-id="${i.id}" spellcheck="false" aria-label="Text of ${i.id}">${esc(t)}</textarea>${U.ed==='src'?'':`<div class="prev">${mdv(t)}</div>`}</div></div>`}
function lunaPage(i,extra){return head(i,extra)+`<p class="say">${sentence(i)}</p><p class="hint">There are no accounts or folders to choose. ${i.mine===null?'Edit and save to make it yours.':"Luna's version is kept beside it."}</p>
 <div class="fx fxw" style="margin:4px 0 8px">${btn(U.cmp?"Hide Luna's version":"Show Luna's version",'cmp')}${i.mine===null?'':btn("Go back to Luna's version…",'lback:'+i.id)}</div>${U.cmp?`<div class="card"><h3>Luna's version</h3><div class="pad" style="white-space:pre-wrap">${esc(i.own)}</div></div>`:''}`+editor(i)}
function hookPage(i,extra){const on=hookKeys(i),plain=!i.type;
 return head(i,extra)+`<p class="say">${sentence(i)}</p>${on.length>1?`<p class="hint">Each account has its own copy. A change to one leaves the others as they are.</p>`:''}
 <div class="card"><div class="set"><span class="l">When</span><span>${cap(evt(i.event))} <span class="t2">${i.event}</span></span></div>${i.matcher?`<div class="set"><span class="l">Only for</span><span>${esc(i.matcher)}</span></div>`:''}
 <div class="set"><span class="l">${plain?'Command':'Address'}</span><code class="cmdl">${esc(i.cmd)}</code></div><div class="set"><span class="l">Timeout</span><span>${i.timeout} seconds</span></div></div>
 <div class="card"><h3>Accounts with this hook</h3>${on.map(k=>{const st=i.on[k],a=hAcc(k);return`<div class="hr"><div>${prov(a.p)} <b>${a.k}</b>${/@/.test(k)?` in ${ENV}`:''} &nbsp;<span class="${HS[st][0]}">${HS[st][1]}</span></div><div class="fx">${plain?btn('Edit…',`hookform:${i.id}:${k}`,'sm'):''}${btn('Remove…',`hookrm:${i.id}:${k}`,'sm')}</div>
 ${st==='missing'?`<div class="d">There is no file at ${esc(i.script)}. Edit the command or put the script back.</div>`:st==='review'?`<div class="d">Type /hooks in a Codex session and approve it there. Luna cannot do it for you. ${lk('Copy /hooks','say:Copied /hooks.')}</div>`:!plain?`<div class="d">Luna edits only command hooks. ${lk('Open settings.json',`say:Opens settings.json of ${a.n} in Accounts.`)} to change it.</div>`:''}</div>`}).join('')}
 ${plain?`<div class="pad">${btn('Add to another account…',`hookform:${i.id}:+`,'sm')}</div>`:''}</div>
 <div class="later"><b>Later:</b> keep a hook and its script in the library once, and tick the accounts that get it (#244).</div>`}
function itemPage(i,o={}){const x=o.back||'';if(i.kind==='hook')return hookPage(i,x);if(i.kind==='luna')return lunaPage(i,x);
 return head(i,x)+`<p class="say">${sentence(i)}</p>${hintMain(i)}<div class="card">${rowAcc(i)}${rowsUse(i)}${rowFolders(i)}</div>${i.broken?`<div class="alert err" style="flex:none"><span>${i.broken}. Write one below and save it.</span></div>`:''}${editor(i)}`}

/* ---------- Review ---------- */
function review(){const L=DB.reviews;if(!L.length)return`<div class="page pad"><div class="empty"><h2>Nothing to review</h2><p class="t2">When a session changes a skill or an instructions file, its edit waits here for your yes.</p>${btn('Back to the library','view:home','on')}</div></div>`;
 const r=L.find(x=>x.id===U.rv)||L[0],last=(r.page||1)>=r.pages,ready=!r.refuse&&last&&(!r.binary||r.seen),can=L.filter(x=>!x.stay).length;
 return`<div class="bar"><span><b>${L.length} edit${L.length>1?'s':''} from sessions</b> <span class="t2 hide-s">Nothing changes on This PC until you accept.</span></span><span class="grow"></span>${btn(can?`Accept ${can} simple edit${can>1?'s':''}…`:'Each needs its own look','accall','',can?'':'disabled')}</div>
 <div class="two rv ${U.rvo?'open':''}"><div class="list">${L.map(x=>`<button class="it ${x===r?'on':''}" data-a="rv:${x.id}"><b>${x.verb} ${x.item}</b><span>${x.from}${x.stay?' · '+(x.refuse?'reject only':x.waits?'session waiting':'look closely'):''}</span>${x.stay?`<i class="badge att" style="font-style:normal">!</i>`:''}</button>`).join('')}</div>
 <div class="page"><div class="hd">${btn('‹ Back','rvback','sm back')}<h2>${r.verb} ${r.item}</h2><span class="tag">${KIND[r.kind]}</span></div>
 <p class="hint">From <b>${esc(r.by)}</b> on ${r.from}. Its reason: “${esc(r.why)}”</p>
 ${r.refuse?`<div class="alert"><span>${r.refuse}</span></div>`:r.conflict?`<div class="alert"><span>You changed this file since the session read it. Accepting replaces your version.</span></div>`:r.waits?`<div class="alert info"><span>The session waits ${r.waits} more for your answer. After that the edit still stays here.</span></div>`:''}
 <div class="card" style="flex:1 0 auto"><h3>${r.kind==='skill'?`skills\\${r.item}\\SKILL.md`:`instructions\\${r.item}.md`} <span class="dim" style="font-weight:400">${r.size}</span></h3><div class="diff">${(r.diff.concat((r.page||1)>1?r.diff2:[])).map(([c,t])=>`<div class="${c}">${c==='a'?'+ ':c==='r'?'- ':'  '}${esc(t)}</div>`).join('')}</div>${last?'':`<div class="pad">${btn('Show the rest','rvmore:'+r.id,'sm')} <span class="t2">Page 1 of ${r.pages}. Read it all to accept.</span></div>`}${r.binary?`<div class="pad">${tick(`I looked at ${r.binary}`,r.seen,'rvseen:'+r.id)} ${lk('Open it',`say:Opens ${r.binary}.`)}</div>`:''}</div>
 <div class="foot"><span class="t2">The text comes from a session. Read it as untrusted.</span><span class="grow"></span>${btn('Reject',`rvno:${r.id}`)}${btn('Accept',`rvyes:${r.id}`,'on',ready?'':'disabled')}</div></div></div>`}

/* ---------- states of the whole library ---------- */
function banner(){
 if(U.mode==='missing')return`<div class="alert err al"><span class="grow"><b>The library folder is missing</b>${esc(DB.libPath)} cannot be read. Accounts keep the skills and instructions they have.</span>${btn('Try again','retry')}${btn('Choose another…','libdlg')}${btn("Use Luna's default",'libdef')}</div>`;
 if(U.mode==='confirm')return`<div class="alert al"><span class="grow"><b>The skills folder is empty</b>Luna can take the 23 copies out of your accounts. Until you decide, sessions start without them.</span>${btn('Take them out…','takeout','danger')}${btn('Open saved versions','saved')}</div>`;
 return''}
const emptyLib=()=>`<div class="page pad"><div class="empty"><h2>Your library is empty</h2><p class="t2" style="margin-bottom:10px">Write something once here and Luna gives it to the accounts you choose.</p><div class="card">
 ${[['instr','Instructions','Text every session reads when it starts. Example: which language to answer in.','new:instr'],['skill','Skill','A folder with know-how for one kind of work. Example: how you cut a release.','new:skill'],['hook','Hook','A command the CLI runs on an event. Example: check a command before it runs.','hookform:new']].map(([k,n,d,a])=>`<div class="hr"><div><b>${n}</b><div class="d">${d}</div></div>${btn('New…',a,k==='instr'?'on':'')}</div>`).join('')}</div><p class="t2">Have a library already? ${lk('Choose its folder','libdlg')}</p></div></div>`;

/* ---------- the two views ---------- */
/* Pick a thing, read one sentence about who gets it, change it right under the sentence. */
function home(){
  const ks=U.kind==='all'?GROUPS.map(g=>g[0]):[U.kind],all=ks.flatMap(shown);
  const off=U.env==='off'&&ks.includes('hook');let i=U.id&&item(U.id);if(!i||hidden(i.kind)||i.kind==='hook'&&!hookKeys(i).length)i=all[0];if(i)U.id=i.id;
  const row=x=>{const b=badge(x);return`<button class="it ${x===i?'on':''}" data-a="open:${esc(x.id)}"><b>${esc(x.id)}</b><span>${esc(short(x))}</span>${b?`<i class="badge ${b[0]}" style="font-style:normal">${b[1]}</i>`:''}</button>`};
  return`<div class="bar">${seg(KINDS(),U.kind,'kind')}<span class="grow"></span><input class="in" data-k="q" value="${esc(U.q)}" placeholder="Find" aria-label="Find">${newMenu()}</div>
  <div class="two ${U.open?'open':''}"><div class="list">${ks.map(k=>{const g=GROUPS.find(x=>x[0]===k),l=shown(k);return`${U.kind==='all'?`<div class="gh">${g[1]}</div>`:`<div class="gh" style="font-weight:400">${cap(g[2])}</div>`}${l.map(row).join('')||`<div class="gh" style="font-weight:400">${U.q?'Nothing found':hidden(k)?(U.mode==='confirm'?'The folder is empty':'Not readable now'):'None yet'}</div>`}`}).join('')}${off?`<div class="gh" style="font-weight:400;flex-wrap:wrap">dev-box is stopped, so its hooks are not listed. ${lk('Start dev-box','startenv')}</div>`:''}</div>
  <div class="page">${i?itemPage(i,{back:btn('‹ List','back','sm back')}):`<div class="empty"><h2>Nothing here yet</h2><p class="t2">Use New to add the first one.</p></div>`}</div></div>`}
/* The opposite question: what does this one session get, and why. */
function session(){const q=U.sess,off=q.place==='env'&&U.env==='off',here=ACC.filter(a=>a.at.includes(q.place)),there=ACC.filter(a=>!a.at.includes(q.place));
  const bar=`<div class="ask"><span>What does a</span>${pick('s1',[['chat','chat','you start it'],['lead','lead','it can start helpers'],['helper','helper']],q.role,'sess:role')}<span>on</span>${pick('s2',[...here.map(a=>[a.k,a.n]),...there.map(a=>[a.k,a.n,`only ${a.at[0]==='pc'?'on '+PC:'in '+ENV}`])],q.acc,'sess:acc')}<span>in</span>${pick('s3',folderOpts(tree(q.place).length?'any other folder':'any folder',q.place),q.folder,'sess:folder')}<span>on</span>${pick('s4',[['pc',PC],['env',ENV]],q.place,'sess:place')}<span>get?</span></div>`;
  if(off)return`<div class="page pad">${bar}<div class="empty"><h2>dev-box is stopped</h2><p class="t2" style="margin-bottom:8px">Start it to see what its sessions get.</p>${btn('Start dev-box','startenv','on')}</div></div>`;
  const a=acc(q.acc),res=DB.items.filter(i=>!hidden(i.kind)).map(i=>[i,gets(i,q)]).filter(x=>x[1]);
  if(q.place==='pc'&&DB.ownFile[q.acc])res.unshift([{id:`Its own ${PROV[a.p].f}`,kind:'instr',file:1},{ok:true,why:'Not from the library. Luna never changes it.'}]);
  const go=(i,v)=>i.file?lk('Open its folder',`say:Opens the folder of ${a.n}.`):lk(i.kind==='luna'?'Open':'Change',`from:${i.id}:${v.fix||''}`);
  const col=(ok,t)=>{const l=res.filter(x=>x[1].ok===ok);return`<div class="card"><h3>${t} <span class="tag">${l.length}</span></h3>${GROUPS.map(g=>{const r=l.filter(x=>x[0].kind===g[0]);return r.length?`<div class="kd">${g[1]}</div>`+r.map(([i,v])=>`<div class="rs"><span class="${ok?'good':'no'}">${ok?'✓':'✕'}</span><b>${esc(i.id)}</b><span class="y">${esc(v.why)}</span>${go(i,v)}</div>`).join(''):''}).join('')||'<div class="pad t2">Nothing.</div>'}</div>`};
  return`<div class="page pad">${bar}<div class="cols">${col(true,'Gets')}${col(false,'Does not get')}</div></div>`}

/* ---------- dialogs ---------- */
const dlg=(title,body,foot,w='')=>`<div class="scrim"><div class="dlg ${w}" role="dialog" aria-label="${esc(title)}"><div class="dh"><b>${title}</b><span class="grow"></span><button class="btn sq flat" data-a="close" aria-label="Close">✕</button></div><div class="db">${body}</div><div class="df"><span class="grow"></span>${foot}</div></div></div>`;
const cancel=btn('Cancel','close');
function dialog(){const d=U.dlg;if(!d)return'';const i=d.id&&item(d.id);
 switch(d.t){
 case'new':{const n=d.draft,o=isMain(n)&&DB.items.filter(m=>isMain(m)&&KEYS.some(k=>m.acc[k]&&n.acc[k])&&(m.places.pc&&n.places.pc||m.places.env&&n.places.env)).map(m=>m.id);
  return dlg(n.kind==='skill'?'New skill':'New instructions',`<div class="fl"><span class="l">Name</span><input class="in" data-k="name" value="${esc(n.id)}" placeholder="${n.kind==='skill'?'release-notes':'work-rules'}"></div><p id="nameerr" class="bad" ${d.err?'':'hidden'}>${d.err||''}</p>
  <p class="say" style="font-size:12px;margin:0 0 6px">${sentence(n)}</p><div class="card">${rowAcc(n).replaceAll('acc:'+n.id,'acc:@')}${rowsUse(n).replaceAll(`:${n.id}:`,':@:')}</div>${o&&o.length?`<p class="warn">It replaces ${list(o)} for the accounts you ticked.</p>`:''}<p class="t2">You write the text next.</p>`,cancel+btn('Create','create','on'))}
 case'rename':return dlg('Rename '+d.id,`<div class="fl"><span class="l">New name</span><input class="in" data-k="name" value="${esc(d.id)}"></div><p id="nameerr" class="bad" ${d.err?'':'hidden'}>${d.err||''}</p><p class="t2">Everyone who gets it keeps it. In a chat, use the new name.</p>`,cancel+btn('Rename','dorename','on'));
 case'del':return dlg(`Delete ${d.id}?`,`<p>Sessions that get it now no longer get it from their next start.</p><p class="t2">Luna keeps the file in its backups for 30 days.</p>`,cancel+btn('Delete','dodel','danger'));
 case'unsaved':return dlg('Save your text?',`<p>${dirty?dirty.id:''} has changes you did not save.</p>`,cancel+btn('Throw away','drop')+btn('Save','savego','on'));
 case'lback':return dlg("Go back to Luna's version?",`<p>Your version of ${d.id} moves to Luna's backups, kept 30 days.</p>`,cancel+btn('Go back','dolback','on'));
 case'lib':return dlg('Choose the library folder',`<p class="t2">Luna reads skills and instructions from this folder.</p><div class="card">${['E:\\Dotfiles\\luna-library','E:\\Programs\\Luna\\library','E:\\Backup\\library'].map(p=>`<div class="hr"><span>${p}</span>${btn(p===DB.libPath&&U.mode!=='missing'?'In use':'Use this',`libset:${p}`,'sm',p===DB.libPath&&U.mode!=='missing'?'disabled':'')}</div>`).join('')}</div>`,cancel);
 case'libconfirm':return dlg('Use this folder?',`<p><b>${esc(d.path)}</b></p><p>What is in it replaces what your accounts have from the library now.</p>`,cancel+btn('Use this folder','libgo','on'));
 case'takeout':return dlg('Take the skills out?',`<p>Luna removes 23 skill copies from 4 accounts.</p><p class="t2">Edited copies go to the backups first.</p>`,cancel+btn('Take them out','dotake','danger'));
 case'saved':return dlg('Saved versions',`<p class="t2">What Luna replaced, kept in library-conflicts.</p><div class="card">${[['Review batch 2026-12-23 14:05','commit-message, api-mocks (Added)'],['2026-12-20 09:12','container-rules']].map(([a,b])=>`<div class="hr"><div><b>${a}</b><div class="d">${b}</div></div>${btn('Open','say:Opens the folder in Explorer.','sm')}</div>`).join('')}</div>`,btn('Close','close','on'));
 case'accall':{const y=DB.reviews.filter(r=>!r.stay),n=DB.reviews.filter(r=>r.stay);return dlg(`Accept ${y.length} edit${y.length>1?'s':''}?`,`<div class="card"><h3>Will be accepted</h3>${y.map(r=>`<div class="hr"><div><b>${r.verb} ${r.item}</b><div class="d">${r.from} · SKILL.md</div></div></div>`).join('')}</div><div class="card"><h3>Stay in Review</h3>${n.map(r=>`<div class="hr"><div><b>${r.verb} ${r.item}</b><div class="d">${r.stay}</div></div></div>`).join('')}</div>`,btn('Refresh list','say:The list is up to date.')+cancel+btn(`Accept ${y.length} edit${y.length>1?'s':''}`,'doaccall','on'))}
 case'folders':return dlg('Project folders',`<p class="t2">A folder can have its own choice of accounts for each skill. It covers everything inside, worktrees too. A folder inside another goes first.</p>${[['pc',PC],['env',ENV]].map(([p,n])=>`<div class="card"><h3>${n}</h3>${U.env==='off'&&p==='env'?`<div class="hr"><span class="t2">dev-box is stopped. Start it to change its folders.</span>${btn('Start dev-box','startenv','sm')}</div>`:tree(p).map(f=>{const sk=DB.items.filter(i=>i.folders),c=sk.filter(i=>i.folders[f.id]).map(i=>i.id),o=outer(f),fol=o?sk.filter(i=>!i.folders[f.id]&&ruleOf(i,f.id)):[],up=parentPath(f.path);return`<div class="hr" style="padding-left:${10+depth(f)*18}px"><div><b>${esc(f.path)}</b><div class="d">${[c.length?'Has its own choice for '+list(c):'No choices of its own',...fol.map(i=>`${i.id} as in ${label(ruleOf(i,f.id))}`)].map(esc).join('. ')}.</div></div><div class="fx">${c.length&&/[\\/]/.test(up)?btn(`Use for all of ${esc(o&&o.path===up?label(o.id):up)}`,'widen:'+f.id,'sm'):''}${btn('Remove','frmdir:'+f.id,'sm')}</div></div>`}).join('')||'<div class="pad t2">No folders yet.</div>'}</div>`).join('')}`,btn('Add a folder…','browse:')+btn('Done','close','on'),'wide');
 case'browse':return dlg('Add a project folder',`${[['pc',PC,['E:\\Projects\\api','E:\\Projects\\site','E:\\Projects\\docs']],['env',ENV,['~/projects/shop-api','~/projects/mail']]].map(([p,n,l])=>`<div class="card"><h3>${n}</h3>${U.env==='off'&&p==='env'?`<div class="hr"><span class="t2">dev-box is stopped.</span>${btn('Start dev-box','startenv','sm')}</div>`:l.filter(x=>!DB.folders.some(f=>f.path===x)).map(x=>`<div class="hr"><span>${x}</span>${btn('Add',`fnew:${p}:${x}`,'sm')}</div>`).join('')}</div>`).join('')}`,cancel);
 case'hook':{const h=d.h,a=hAcc(h.acc),env=/@/.test(h.acc),file=a.p==='claude'?'settings.json':'config.toml';return dlg(d.id&&!d.copy?`Edit hook on ${hName(h.acc)}`:'New hook',`${h.acc==='home'?`<div class="alert"><span>claude/home copies its settings from claude/work. The next sync can undo this change.</span></div>`:''}
  ${d.id&&!d.copy?'':`<div class="fl"><span class="l">Account</span><span>${pick('h1',hookAccs(),h.acc,'hset:acc')}</span></div>`}
  <div class="fl"><span class="l">When</span><span>${pick('h2',EVENTS.map(e=>[e[0],cap(e[1]),e[0]]),h.event,'hset:event')}</span></div>
  <div class="fl"><span class="l">Only for</span><input class="in" data-k="matcher" value="${esc(h.matcher)}" placeholder="Every tool. Or a matcher, such as Bash|Edit"></div>
  <div class="fl"><span class="l">Command</span><input class="in" data-k="cmd" value="${esc(h.cmd)}" placeholder="${env?'bash ~/hooks/check.sh':'python3 E:\\Hooks\\check.py'}"></div>
  <div class="fl"><span class="l">Timeout</span><span class="fx"><input class="in" style="width:70px" data-k="timeout" value="${h.timeout}"> seconds</span></div><p class="bad" ${d.err?'':'hidden'}>${d.err||''}</p>
  <p class="t2">Luna writes it to ${file} of ${hName(h.acc)} and does not run it. Sessions you start after that use it.${a.p==='codex'?' Codex asks you to review it first.':''}</p>`,cancel+btn('Save','hooksave','on'))}
 case'hookrm':{const a=hAcc(d.acc);return dlg(`Remove the hook from ${hName(d.acc)}?`,`<code class="cmdl">${esc(i.cmd)}</code><p style="margin-top:8px">${Object.keys(i.on).length>1?'The other accounts keep theirs. ':''}The script itself stays where it is.</p>${a.p==='codex'?'<p class="warn">Codex keeps its review by place in the file. No other hook moves here.</p>':''}`,cancel+btn('Remove','dohookrm','danger'))}
 }return''}

/* ---------- actions ---------- */
const hookAccs=()=>[...ACC.filter(a=>a.at.includes('pc')).map(a=>[a.k,a.n]),...(U.env==='on'?ACC.filter(a=>a.at.includes('env')).map(a=>[a.k+'@env',`${a.n} in ${ENV}`]):[])];
let snap=()=>undo=JSON.stringify(DB);
const toast=(t,u)=>{U.toast={t,u}};
const ids=/^@$/;
const tgt=id=>ids.test(id)?U.dlg.draft:item(id);
function setAcc(set,k,on){if(k==='all'||k==='none')KEYS.forEach(x=>set[x]=k==='all');else set[k]=on===undefined?!set[k]:on}
function claim(i){ // one main file per account and place
 if(!isMain(i))return[];const hit=[];DB.items.forEach(o=>{if(o===i||!isMain(o))return;if(!(o.places.pc&&i.places.pc||o.places.env&&i.places.env)||bothPlaces(o)&&!bothPlaces(i))return;KEYS.forEach(k=>{if(o.acc[k]&&i.acc[k]){o.acc[k]=false;if(!hit.includes(o.id))hit.push(o.id)}})});return hit}
const clash=i=>isMain(i)&&DB.items.find(o=>o!==i&&isMain(o)&&(o.places.pc===i.places.pc&&o.places.env===i.places.env||bothPlaces(i))&&KEYS.some(k=>o.acc[k]&&i.acc[k]));
const done=(i)=>{if(!item(i.id)||i!==item(i.id))return;toast(`Saved. ${short(i)}.`,1)};
const goItem=id=>{U.view='home';U.id=id;U.open=true;U.rule=null;U.cmp=false;const i=item(id);if(U.kind!=='all'&&i.kind!==U.kind)U.kind=i.kind;U.q=''};
const badName=(n,k)=>!n.trim()?'Type a name.':/[\\/:*?"<>|]/.test(n)||/^(con|nul|prn|aux)$/i.test(n)?'This name cannot be a folder name. Leave out / \\ and :':DB.items.some(i=>i.kind===k&&i.id.toLowerCase()===n.toLowerCase())?'You already have one with this name.':'';
const A={
 x(){},menu(id){U.menu=U.menu===id?null:id},close(){U.dlg=null;U.pend=null},say(...t){toast(t.join(':'))},
 view(v){U.view=v;U.open=false;U.rvo=false},kind(k){U.kind=k;U.open=false;U.view='home';const f=shown(k)[0];if(k!=='all'&&f)U.id=f.id;if(k==='all')U.id=null},
 open(id){goItem(id)},back(){U.open=false},ed(v){U.ed=v},cmp(){U.cmp=!U.cmp},rule(f){U.rule=f||null},
 acc(id,k){const i=tgt(id);if(!ids.test(id))snap();setAcc(i.acc,k);const h=ids.test(id)?[]:claim(i);done(i);if(h.length)toast(`Saved. It replaces ${list(h)} there.`,1)},
 role(id,r){const i=tgt(id),n=!i.roles[r];if(!n&&ROLES.filter(x=>i.roles[x[0]]).length===1)return toast('Keep at least one kind of session.');snap();i.roles[r]=n?1:0;const c=!ids.test(id)&&clash(i);if(c){i.roles[r]=0;return toast(`${c.id} is already the main file there. Untick its accounts first.`)}done(i)},
 place(id,p){const i=tgt(id),n=!i.places[p];if(!n&&!(i.places.pc&&i.places.env))return toast('Keep at least one place.');snap();i.places[p]=n?1:0;const c=!ids.test(id)&&clash(i);if(c){i.places[p]=0;return toast(`${c.id} is already the main file there. Untick its accounts first.`)}done(i)},
 fadd(id,f){snap();const i=item(id),o=ruleOf(i,f);i.folders[f]={...(o?i.folders[o]:i.acc)};U.rule=f;toast(`Now choose who gets ${id} in ${label(f)}.`,1)},
 facc(id,f,k){snap();const i=item(id);setAcc(i.folders[f],k);done(i)},frm(id,f){snap();const i=item(id);delete i.folders[f];U.rule=null;done(i)},
 'new'(k){U.dlg={t:'new',draft:k==='skill'?skill('','',S('*')):instr('','',S(),{body:''})}},
 create(){const n=U.dlg.draft,e=badName(n.id,n.kind);if(e){U.dlg.err=e;return}snap();n.id=n.id.trim();n.text=n.kind==='skill'?md(n.id,'','# '+n.id+'\n\n'):'# '+n.id+'\n\n';const at=DB.items.map(i=>i.kind).lastIndexOf(n.kind);DB.items.splice(at<0?0:at+1,0,n);claim(n);U.dlg=null;if(U.mode!=='missing')U.mode='normal';goItem(n.id);toast(`Created. ${short(n)}.`,1)},
 rename(id){U.dlg={t:'rename',id,name:id}},dorename(){const d=U.dlg,i=item(d.id);if(d.name===d.id){U.dlg=null;return}const e=badName(d.name,i.kind);if(e){d.err=e;return}snap();i.text=i.text.replace('name: '+i.id,'name: '+d.name);DB.reviews.forEach(r=>{if(r.item===i.id)r.item=d.name});i.id=d.name;U.id=d.name;U.dlg=null;toast(`Renamed to ${d.name}.`,1)},
 del(id){U.dlg={t:'del',id}},dodel(){snap();const id=U.dlg.id;DB.items=DB.items.filter(i=>i.id!==id);U.dlg=null;U.id=null;U.open=false;toast(`Deleted ${id}. It is in the backups for 30 days.`,1)},
 save(){const i=item(dirty.id);snap();if(i.kind==='luna')i.mine=dirty.text;else{i.text=dirty.text;if(i.broken&&dirty.text.trim())delete i.broken}dirty=null;toast('Saved. Sessions get it from their next start.',1)},
 reload(){dirty=null;toast('Read again from disk.')},drop(){dirty=null;const p=U.pend;U.dlg=null;U.pend=null;if(p)run(p)},savego(){const p=U.pend;A.save();U.dlg=null;U.pend=null;if(p)run(p)},
 lback(id){U.dlg={t:'lback',id}},dolback(){snap();item(U.dlg.id).mine=null;dirty=null;U.dlg=null;toast("Luna's version is back.",1)},
 libdlg(){U.dlg={t:'lib'}},libset(...p){U.dlg={t:'libconfirm',path:p.join(':')}},libgo(){DB.libPath=U.dlg.path;U.dlg=null;U.mode='normal';toast('Luna reads the library from there now.')},libdef(){DB.libPath='E:\\Programs\\Luna\\library';U.mode='normal';toast("Using Luna's default folder.")},
 retry(){U.mode='normal';toast('The folder is back. Everything is up to date.')},takeout(){U.dlg={t:'takeout'}},dotake(){DB.items=DB.items.filter(i=>i.kind!=='skill');U.dlg=null;U.mode='normal';U.id=null;toast('Took 23 copies out.')},saved(){U.dlg={t:'saved'}},
 rv(id){U.rv=id;U.rvo=true},rvback(){U.rvo=false},rvmore(id){DB.reviews.find(r=>r.id===id).page=2},rvseen(id){const r=DB.reviews.find(r=>r.id===id);r.seen=!r.seen},
 rvno(id){DB.reviews=DB.reviews.filter(r=>r.id!==id);U.rvo=false;toast('Rejected. Your version stays.')},rvyes(id){take(id);U.rvo=false;toast('Accepted. Every place that gets it is up to date.')},
 accall(){U.dlg={t:'accall'}},doaccall(){const y=DB.reviews.filter(r=>!r.stay);y.forEach(r=>take(r.id));U.dlg=null;toast(`Accepted ${y.length}. ${DB.reviews.length} still to review.`,'saved')},
 folders(){U.dlg={t:'folders'}},browse(id){U.dlg={t:'browse',id}},fnew(p,...r){snap();const path=r.join(':'),to=U.dlg.id;let id=path.split(/[\\/]/).pop();if(fold(id))id+='-2';DB.folders.push({id,path,place:p});if(to&&item(to)){U.dlg=null;const i=item(to);if(i.places[p]){A.fadd(to,id);return}toast(`${to} is not used there.`)}else U.dlg={t:'folders'};toast(`Added ${id}.`,1)},
 frmdir(id){snap();DB.folders=DB.folders.filter(f=>f.id!==id);DB.items.forEach(i=>i.folders&&delete i.folders[id]);if(U.sess.folder===id)U.sess.folder='';toast(`Removed ${id}. It now goes by the folder it is in, or by your general choice.`,1)},
 widen(id){snap();const f=fold(id),path=parentPath(f.path),was=label(id),keep=[];let to=DB.folders.find(x=>x.path===path&&x.place===f.place);if(!to)DB.folders.push(to={id:path.split(/[\\/]/).pop(),path,place:f.place});
  DB.items.forEach(i=>{if(!i.folders||!i.folders[id])return;if(i.folders[to.id])keep.push(i.id);else{i.folders[to.id]=i.folders[id];delete i.folders[id]}});if(!keep.length)DB.folders=DB.folders.filter(x=>x!==f);if(U.sess.folder===id&&!keep.length)U.sess.folder=to.id;
  toast(keep.length?`${list(keep)} ${keep.length>1?"stay":"stays"} on ${was}: ${label(to.id)} has its own choice.`:`What you chose for ${was} now covers all of ${path}.`,1)},
 startenv(){U.env='on';toast('dev-box is running.')},
 hookform(id,k){const h=id!=='new'&&item(id),copy=k==='+',to=copy?(hookAccs().find(a=>!h.on[a[0]])||hookAccs()[0])[0]:k;U.dlg=h?{t:'hook',id,copy,from:k,h:{acc:to,event:h.event,matcher:h.matcher,cmd:h.cmd,timeout:h.timeout}}:{t:'hook',h:{acc:'work',event:'PreToolUse',matcher:'',cmd:'',timeout:60}}},
 hset(f,v){U.dlg.h[f]=v},hooksave(){const d=U.dlg,h=d.h;if(!h.cmd.trim()){d.err='Type the command to run.';return}snap();const st=hAcc(h.acc).p==='codex'?'review':'ok';let o=d.id&&item(d.id);if(o&&!d.copy)delete o.on[h.acc];
  let t=DB.items.find(i=>i.kind==='hook'&&i.event===h.event&&i.matcher===h.matcher&&i.cmd===h.cmd);if(t)t.on[h.acc]=/missing/.test(o&&o.on[d.from])?'missing':st;else{const base=(h.cmd.match(/[\w-]+\.\w+(?=["\s]|$)/)||[h.cmd.split(' ')[0]])[0];let id=base,n=2;while(item(id)&&(item(id)!==o||Object.keys(o.on).length))id=`${base} (${n++})`;t=hook(id,h.event,h.matcher,h.cmd,h.timeout,{[h.acc]:st});if(o&&!d.copy&&!Object.keys(o.on).length)DB.items.splice(DB.items.indexOf(o),1,t);else DB.items.splice(DB.items.map(i=>i.kind).lastIndexOf('hook')+1||DB.items.length,0,t)}
  t.timeout=h.timeout;U.dlg=null;if(U.mode==='empty')U.mode='normal';goItem(t.id);toast(st==='review'?'Saved. Now review it in Codex.':`Saved to ${hName(h.acc)}.`,1)},
 hookrm(id,k){U.dlg={t:'hookrm',id,acc:k}},dohookrm(){snap();const d=U.dlg,i=item(d.id);delete i.on[d.acc];if(!Object.keys(i.on).length){DB.items=DB.items.filter(x=>x!==i);U.id=null;U.open=false}U.dlg=null;toast(`Removed from ${hName(d.acc)}.`,1)},
 sess(k,v){const q=U.sess;q[k]=v;if(k==='acc'&&!exists(v,q.place)){q.place=acc(v).at[0];q.folder=''}if(k==='place'){q.folder='';if(!exists(q.acc,v))q.acc=ACC.find(a=>a.at.includes(v)).k}},
 from(id,fix){goItem(id);U.kind='all';if(fix)U.rule=fix},
 undo(){DB=JSON.parse(undo);undo=null;if(U.id&&!item(U.id)){U.id=null;U.open=false}if(U.rule&&(!U.id||!item(U.id).folders||!item(U.id).folders[U.rule]))U.rule=null;U.toast=null},untoast(){U.toast=null},
 panel(p){U.panel=p;U.menu=null},hooks(){U.panel='library';A.kind('hook')},gorev(){U.panel='library';U.view='review';U.rvo=false},theme(){theme(document.documentElement.dataset.theme==='dark'?'light':'dark')}
};
function take(id){const r=DB.reviews.find(x=>x.id===id);if(r.isNew)DB.items.splice(DB.items.map(i=>i.kind).lastIndexOf('skill')+1,0,skill(r.item,'Mocks the payment API',S('*')));else{const i=item(r.item);if(i)r.diff.concat(r.diff2||[]).filter(x=>x[0]==='a').forEach(x=>i.text+=x[1]+'\n')}DB.reviews=DB.reviews.filter(x=>x.id!==id)}
const LEAVE=/^(open|view|kind|back|rename|del|panel|hooks|gorev|libset|undo|from|lback)\b/;
function run(a){
 if(dirty&&LEAVE.test(a)){U.menu=null;U.pend=a;U.dlg={t:'unsaved'};return}
 const [n,...r]=a.split(':');if(n!=='menu')U.menu=null;if(!/^(menu|undo)$/.test(n))U.toast=null;A[n](...r)}

/* ---------- the window ---------- */
function accounts(){return`<div class="pn"><div class="pt"><b>Accounts</b><span class="grow"></span><button class="btn sq flat" data-a="panel:library" aria-label="Close">✕</button></div><div class="page pad"><p class="hint">Only what leads to the library is drawn here.</p><div class="card">${hookAccs().map(([k])=>{const a=hAcc(k),n=DB.items.filter(i=>i.kind==='hook'&&i.on[k]).length;return`<div class="hr"><div>${prov(a.p)} <b>${a.k}</b>${/@/.test(k)?` in ${ENV}`:''}</div>${lk(`${n} hook${n===1?'':'s'} in Library`,'hooks')}</div>`}).join('')}</div></div></div>`}
function library(){const e=isEmpty()&&U.view!=='review'&&!(U.id&&item(U.id)),n=DB.reviews.length;
 return`<div class="pn"><div class="pt"><b>Library</b>${seg([['home','Everything'],['session','Check a session'],['review',n?`Review ${n}`:'Review']],U.view,'view')}<span class="grow"></span>${problemMenu()}${folderMenu()}<button class="btn sq flat hide-s" data-a="say:In Luna this closes the panel." aria-label="Close">✕</button></div>${banner()}${U.view==='review'?review():e?emptyLib():U.view==='session'?session():home()}</div>`}
let last='';
function render(){
 const w=$('.win'),keep={};w.querySelectorAll('.list,.page,.db,.src').forEach(e=>keep[e.classList[0]]=[e.scrollTop,e.scrollLeft]);
 const f=document.activeElement,fk=f&&f.dataset&&(f.dataset.k?`[data-k="${f.dataset.k}"]`:f.dataset.a?`[data-a="${CSS.escape(f.dataset.a)}"]`:''),ss=f&&f.dataset&&f.dataset.k&&f.dataset.k!=='ed'?[f.selectionStart,f.selectionEnd]:null;
 const key=[U.view,U.id,U.open,U.kind,U.panel,U.dlg&&U.dlg.t].join();
 w.innerHTML=`<div class="wt"><b>Luna</b><span class="grow"></span>${menu('main','Menu',mi('Library','panel:library')+mi('Accounts','panel:accounts'),'btn sm','right')}<span class="wc hide-s dim">— ▢ ✕</span></div><div class="board">Your panes</div>
 <div class="sb"><span>2 working</span><span class="grow"></span>${DB.reviews.length?btn('Review '+DB.reviews.length,'gorev','sm hide-s',U.view==='review'&&U.panel==='library'?'disabled':''):''}</div>${U.panel==='accounts'?accounts():library()}${dialog()}
 ${U.toast?`<div class="toast" role="status"><span>${esc(U.toast.t)}</span>${U.toast.u==='saved'?btn('Open saved versions','saved','sm'):U.toast.u&&undo?btn('Undo','undo','sm'):''}<button class="btn sq flat" data-a="untoast" aria-label="Dismiss">✕</button></div>`:''}`;
 for(const k in keep){const e=w.querySelector('.'+k);if(e&&(k==='list'||key===last)){e.scrollTop=keep[k][0];e.scrollLeft=keep[k][1]}}last=key;
 if(fk){const e=w.querySelector(fk);if(e){e.focus({preventScroll:true});if(ss)try{e.setSelectionRange(...ss)}catch(_){}}}
 const m=$('.menu',w);if(m){const r=m.getBoundingClientRect(),b=w.getBoundingClientRect();if(r.bottom>b.bottom-6){const up=m.parentNode.getBoundingClientRect().top-b.top-12,dn=b.bottom-r.top-10;if(up>dn){m.style.top='auto';m.style.bottom='calc(100% + 5px)';m.style.maxHeight=up+'px'}else m.style.maxHeight=dn+'px'}if(r.right>b.right-4)m.style.transform=`translateX(${b.right-6-r.right}px)`;if(r.left<b.left+4)m.style.transform=`translateX(${b.left+6-r.left}px)`}
 const on=$('.it.on',w);if(on&&!keep.list)on.scrollIntoView({block:'nearest'});
 w.querySelectorAll('.it b,.it span,.hd h2').forEach(e=>{if(e.scrollWidth>e.clientWidth+1)e.title=e.textContent});
}
document.addEventListener('click',e=>{const t=e.target.closest('[data-a]');if(t&&!t.disabled){run(t.dataset.a);render()}else if(U.menu&&!e.target.closest('.menu')){U.menu=null;render()}});
document.addEventListener('input',e=>{const t=e.target,k=t.dataset.k;if(!k)return;
 if(k==='q'){U.q=t.value;render()}else if(k==='ed'){const i=item(t.dataset.id),was=i.kind==='luna'?(i.mine??i.own):i.text;dirty=t.value===was?null:{id:i.id,text:t.value};$('#dirty').textContent=dirty?'Not saved':'';$('#save').disabled=!dirty;$('.gut').textContent=t.value.split('\n').map((_,n)=>n+1).join('\n');const p=$('.prev');if(p)p.innerHTML=mdv(t.value)}
 else if(k==='name'){if(U.dlg.draft)U.dlg.draft.id=t.value;else U.dlg.name=t.value;U.dlg.err='';$('#nameerr').hidden=true}
 else if(U.dlg&&U.dlg.h)U.dlg.h[k]=k==='timeout'?parseInt(t.value,10)||0:t.value});
document.addEventListener('scroll',e=>{if(e.target.classList&&e.target.classList.contains('src'))$('.gut').scrollTop=e.target.scrollTop},true);
document.addEventListener('keydown',e=>{if(e.key==='Escape'){if(U.menu)U.menu=null;else if(U.dlg){U.dlg=null;U.pend=null}else if(U.toast)U.toast=null;else return;render()}
 if((e.ctrlKey||e.metaKey)&&e.key==='s'){e.preventDefault();if(dirty){run('save');render()}else if(U.dlg&&U.dlg.t==='hook'){run('hooksave');render()}}
 if(e.key==='Enter'&&e.target.dataset&&e.target.dataset.k==='name'){run(U.dlg.t==='new'?'create':'dorename');render()}});

/* ---------- the page around the window: scenes, size, theme ---------- */
const SCENES=[['list','The list'],['everyone','A skill for everyone'],['onlywork','One account, not in one folder'],['places','Two files, one per place'],['helpers','A file for helpers only'],['inner','A folder inside another'],['broken','A skill without its file'],['hook','A hook on three accounts'],['envhook','A hook in an environment'],['missing','A hook without its script'],['codex','A Codex hook to review'],['session','What a session gets'],['ownfile','A session with its own file'],['envsession','A session in an environment'],['problem','The library folder is missing'],['confirm','The last skills go away'],['stopped','A stopped environment'],['empty','An empty library'],['review','Review'],['create','A new skill'],['luna',"Luna's texts"],['accounts','From Accounts to hooks']];
function scene(s){DB=fresh();U=fresh0();undo=null;dirty=null;
 const it={everyone:'commit-message',onlywork:'release',places:'pc-rules',helpers:'helper-brief',hook:'check_command.py',missing:'notify.ps1',codex:'codex_done.py',envhook:'check_paths.sh',inner:'codex-patterns',broken:'draft-notes',luna:'role-lead'}[s];
 if(it)goItem(it);const ask=q=>{U.view='session';Object.assign(U.sess,q)};if(s==='session')ask({folder:'luna'});if(s==='ownfile')ask({acc:'lab'});if(s==='envsession')ask({acc:'box',place:'env'});if(s==='problem')U.mode='missing';if(s==='confirm')U.mode='confirm';if(s==='stopped'){U.env='off';ask({place:'env'})}
 if(s==='empty'){DB.items=DB.items.filter(i=>i.kind==='luna');DB.reviews=[];DB.folders=[];U.mode='empty'}if(s==='review')U.view='review';if(s==='create')A.new('skill');if(s==='accounts')U.panel='accounts';
 render()}
function theme(t){document.documentElement.dataset.theme=t;try{localStorage.setItem('luna-mock-theme',t)}catch(e){}const b=$('#th');if(b)b.textContent='Theme: '+t}
function start(){const h=new URLSearchParams(location.hash.slice(1));
 document.body.insertAdjacentHTML('afterbegin',`<header class="mk"><b>Library</b><span class="t2">the approved design</span><label>Show <select class="in" id="sc">${SCENES.map(([v,t])=>`<option value="${v}">${t}</option>`).join('')}</select></label><label>Window <select class="in" id="sz"><option value="">1000 × 620</option><option value="small">683 × 400</option><option value="large">1360 × 820</option></select></label><span class="grow"></span><button class="btn" id="th">Theme</button></header><div class="stage"><div class="win"></div></div>`);
 $('#sc').onchange=e=>{location.hash=new URLSearchParams({s:e.target.value,...($('#sz').value?{size:$('#sz').value}:{})})};$('#sz').onchange=e=>{$('.win').dataset.size=e.target.value;render()};$('#th').onclick=()=>theme(document.documentElement.dataset.theme==='dark'?'light':'dark');
 const go=()=>{const p=new URLSearchParams(location.hash.slice(1));$('#sc').value=p.get('s')||'list';$('#sz').value=p.get('size')||'';$('.win').dataset.size=$('#sz').value;scene($('#sc').value)};
 let t='dark';try{t=localStorage.getItem('luna-mock-theme')||t}catch(e){}theme(h.get('theme')||t);window.addEventListener('hashchange',go);go()}
start();
