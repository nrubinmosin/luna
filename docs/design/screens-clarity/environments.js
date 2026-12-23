/* Environments: a list whose second lines say how each one is, one page per environment. U.env: which one.
   p.st: on, off, start, upd, load (being made, p.step 1 to 3), or a trouble: err, part, link, old, fix, gone, nodock. */
const envs=()=>DB.places.filter(p=>p.id!=='pc');
const ENVST={on:'running',off:'stopped',start:'starting…',upd:'updating…',load:'being made…',err:'did not start',part:'only half made',link:'running, no contact',old:'needs an update to connect',fix:'an update broke off',gone:'removal broke off',nodock:'Docker is not running'};
const trouble=p=>['err','part','link','old','fix','gone','nodock'].includes(p.st);
/* What another screen offers for a place that is not up: Start for a stopped one, its page for any trouble. */
const wayin=p=>p.st==='off'?lk('Start '+p.n,'envstart:'+p.id):trouble(p)?lk('Open '+p.n,'env:'+p.id):'';
const notup=(p,then)=>p.st==='off'?`${p.n} is stopped. ${then} once it runs.`:`${p.n}: ${ENVST[p.st]}.`;

const set1=(id,o)=>Object.assign(place(id),o);
Object.assign(A,{
 env(id){U.panel='envs';U.env=id;U.open=true;U.nc=null;U.dlg=null},
 envstart(id){set1(id,{st:'start',err:null})},
 envok(id){set1(id,{st:'on',err:null});if(U.nc&&U.nc.place===id)A.ncplace(id)},
 envstop(id){set1(id,{st:'off'});U.dlg=null;U.toast=`${place(id).n} is stopped.`},
 envupd(id){set1(id,{upd:null,st:'upd',err:null});U.dlg=null},
 envdel(id){DB.places=DB.places.filter(p=>p.id!==id);DB.acc=DB.acc.filter(a=>a.at!==id);U.dlg=null;U.env=null;U.open=false},
 newenv(){U.panel='envs';U.nc=null;U.dlg={t:'newenv',r:[]}},
 mkenv(){const n=(U.newenv||'').trim();if(!n){U.envmsg='Give it a name.';return}if(DB.places.some(p=>p.n===n)){U.envmsg=`${n} is there already.`;return}
  const at=DB.places.length;DB.places.push({id:'e'+at,n,st:'load',step:1,read:[],nets:[],vol:`luna-${n}-home`});DB.folders['e'+at]=[];DB.cxroots['e'+at]={on:false,l:['~/projects']};DB.share['e'+at]={cc:null,cx:null};U.newenv='';A.env('e'+at)},
 envstep(id){const p=place(id);if(p.step<3)p.step++;else{A.envok(id);U.toast=`${p.n} is ready.`}},
 envcancel(id){const n=place(id).n;A.envdel(id);U.toast=`${n} was not made. Nothing of it is left.`},
 envretry(id){set1(id,{st:'load',step:2,err:null})},
 dockerok(){DB.docker=true;envs().forEach(p=>{if(p.st==='nodock')p.st=p.was||'off'})},
 envlist(){DB.envbad=null},envcheck(){DB.envchk=null;U.toast='No updates for your environments.'},
 unread(id,i){place(id).read.splice(i,1)},unnet(id,i){place(id).nets.splice(i,1)},
});
IN.newenv=v=>{U.newenv=v;U.envmsg=''};

const envList=()=>envs().map(p=>`<button class="it ${U.env===p.id?'on':''}" data-a="env:${p.id}"><b>${p.n}</b><span>${ENVST[p.st]}${p.upd&&!trouble(p)?', update ready':''}</span>${trouble(p)||p.upd?'<i class="badge att" style="font-style:normal">!</i>':''}</button>`).join('');

/* One sentence, one line of help and one main button for each state. */
function envPage(p){
 const id=p.id,n=`<b>${p.n}</b>`,ac=DB.acc.filter(a=>a.at===id),on=p.st==='on',up=on||p.st==='link'||p.st==='old',busy=['start','upd','load'].includes(p.st);
 const say={on:p.upd?`${n} is running, and an update for it is ready.`:ac.length?`${n} is running.`:`${n} is running. Add an account to start a chat in it.`,
  off:`${n} is stopped. Nothing in it runs.`,start:`${n} is starting…`,upd:`${n} is being updated…`,load:`${n} is being made…`,
  err:`${n} did not start.`,part:`${n} is only half made.`,link:`${n} runs, but Luna has no contact with it.`,old:`${n} runs another version of Luna, so this window cannot use it.`,
  fix:`An update of ${n} broke off halfway.`,gone:`${n} was not removed completely.`,nodock:`${n} cannot run now: Docker Desktop is not running.`}[p.st];
 const hint={on:p.upd?'Its accounts and projects stay. Let the work in it finish first.':'',off:p.upd?'An update for it is ready. You can update it without starting it.':'Its accounts and projects are kept.',
  start:'This takes up to a minute.',upd:'Its accounts and projects stay. You can close this and go on elsewhere.',load:'You can close this. Luna tells you when it is ready.',
  err:'Its accounts and projects are safe.',part:'Try again goes on under the same name.',link:'Luna keeps trying by itself. What runs in it goes on.',
  old:'Let the work in it finish first. Its accounts and projects stay.',fix:'Its accounts and projects are safe. It can be used again once the update is finished.',gone:'Part of it is still in Docker.',nodock:'Its accounts and projects are safe.'}[p.st];
 const upd=btn('Update…','dlg:envupd:'+id,'on'),term=btn('Open terminal','say:In Luna a terminal opens in its ~/projects folder.'),stop=btn('Stop…','dlg:envstop:'+id);
 const main={on:p.upd?upd:ac.length?'':btn('Add account…','addacc:cc:'+id,'on'),off:btn('Start','envstart:'+id,'on')+(p.upd?btn('Update…','dlg:envupd:'+id):''),err:btn('Try again','envstart:'+id,'on'),part:btn('Try again','envretry:'+id,'on'),
  link:btn('Connect again','envok:'+id,'on'),old:upd,fix:btn('Finish the update','envok:'+id,'on'),gone:btn('Finish removing…','dlg:envdel:'+id,'danger'),load:p.step===1?btn('Cancel the download','envcancel:'+id):''}[p.st]||'';
 const more=busy||p.st==='nodock'?'':p.st==='gone'?(p.forget?menu('envmore','More',mi('Forget…','dlg:envforget:'+id),'btn','right'):''):menu('envmore','More',mi('Remove…','dlg:envdel:'+id)+(p.forget?mi('Forget…','dlg:envforget:'+id):''),'btn','right');
 const step=(i,t,d='')=>hr(t,i===p.step?d:'',i<p.step?'<span class="t2">done</span>':i===p.step?'<b>now</b>':'<span class="t2">next</span>');
 const demo={start:lk('Show it running (mockup)','envok:'+id),upd:lk('Show it done (mockup)','envok:'+id),load:lk('Show the next step (mockup)','envstep:'+id)}[p.st];
 return`<div class="hd">${backb()}<h2>${p.n}</h2><span class="grow"></span>${main}${up?term+stop:''}${more}</div><p class="say">${say}</p>${hint?`<p class="hint">${hint}</p>`:''}${p.err?alertx('err',p.err):''}`
 +(p.st==='load'?card('',step(1,'Download its image','Large the first time: it can take some minutes.')+step(2,'Make the environment')+step(3,'Start it')):'')
 +(demo?`<div style="margin:2px 0 8px">${demo}</div>`:'')
 +(on?card('What it holds',hr('Accounts',ac.length?ac.map(a=>`${full(a)}, ${state(a)}`).join('<br>'):'None yet.',ac.length?lk('Open Accounts','goacc:'+ac[0].id):'')
  +(DB.cli[id]?hr('Claude Code and Codex',`${DB.cli[id].cc.v} and ${DB.cli[id].cx.v}`,lk('Open Updates','sec:updates')):'')
  +hr('Folders Codex trusts',DB.cxroots[id]&&DB.cxroots[id].l.join(', ')||'None',lk('Open Trusted folders','sec:trust'))
  +hr('Settings and Library from This PC',p.behind?`<span class="warn">On their way.</span> ${p.behind}`:'Up to date.')):'')
 +(busy||['gone','part'].includes(p.st)?'':card('Folders of This PC it may read',p.read.map((f,i)=>hr(`<span class="path" style="font-weight:400">${esc(f)}</span>`,'',btn('Remove',`unread:${id}:${i}`,'sm'))).join('')+`<div class="pad t2">Containers it starts may read ${p.read.length?'these':'the folders you add'} without asking. To write, they ask each time.</div>`,btn('Add a folder…','say:In Luna this opens the system folder picker.','sm'))
 +card('Docker networks it may join',p.nets.length?p.nets.map((f,i)=>hr(`<span style="font-weight:400">${esc(f)}</span>`,'',btn('Take back',`unnet:${id}:${i}`,'sm'))).join(''):'<div class="pad t2">None. It asks when it needs one.</div>'))}

const WHATENV='An environment is a separate Linux in Docker, with its own projects, accounts and tools. By itself it does not see the files of This PC.';
const nameField=()=>`<input class="in" data-k="newenv" value="${esc(U.newenv||'')}" placeholder="Such as dev-box" aria-label="Name of the environment">`;
const noEnv=()=>`<div class="page pad"><div class="empty"><h2>No environments yet</h2><p class="say" style="font-size:12px">${WHATENV}</p><div class="card"><div class="pad"><div class="fl"><span class="l">Name</span>${nameField()}</div>${U.envmsg?`<p class="bad" style="margin-bottom:8px">${U.envmsg}</p>`:''}<div class="fx"><span class="grow t2">The first one downloads a large image. That can take some minutes.</span>${btn('Create','mkenv','on',DB.docker?'':'disabled')}</div></div></div><p class="hint">Needs Docker Desktop, installed for all users of this PC.</p></div></div>`;

P.envs=()=>{
 const l=envs(),p=l.find(x=>x.id===U.env)||l[0],making=l.find(x=>x.st==='load'),al=(k,t,b)=>alertx(k,t,b).replace('class="alert','class="al alert');U.env=p&&p.id;
 const why=making?`title="One is being made. Wait until ${making.n} is ready." disabled`:DB.docker?'':'title="Docker Desktop is not running." disabled';
 return`<div class="pn"><div class="pt"><b>Environments</b><span class="grow"></span>${l.length&&!DB.envbad?btn('New environment…','newenv','',why):''}${btn('✕','close','sq flat','aria-label="Close"')}</div>
 ${DB.docker?'':al('err','<b>Docker Desktop is not running.</b>Start it. Luna looks again by itself.',btn('Check now','dockerok','sm'))}
 ${DB.envbad?al('err',`<b>Luna cannot read its list of environments.</b>${DB.envbad}`,btn('Check again','envlist','sm')):''}
 ${DB.envchk&&!DB.envbad?al('',`<b>Luna could not look for updates.</b>${DB.envchk}`,btn('Check again','envcheck','sm')):''}
 ${DB.envbad?'<div class="page pad"><div class="empty"><p class="t2">What you have in Docker is not touched. It shows here once the list can be read.</p></div></div>':!l.length?noEnv():`<div class="two ${U.open?'open':''}"><div class="list" data-sc="list-env">${envList()}</div><div class="page" data-sc="page">${envPage(p)}</div></div>`}</div>`};

/* The Library has its own design. This stand-in shows only what it says about environments, by the rule of wayin(). */
P.library=()=>`<div class="pn"><div class="pt"><b>Library</b><span class="grow"></span>${btn('✕','close','sq flat','aria-label="Close"')}</div><div class="page pad"><div class="empty"><p class="hint">Not the Library: its design is in library-clarity. Here are only its lines about environments.</p>${card('',envs().map(p=>hr(p.n,p.st==='on'?'Up to date.':(p.st==='off'?'Stopped. Its hooks and folders show once it runs.':ENVST[p.st][0].toUpperCase()+ENVST[p.st].slice(1)+'.'),p.st==='on'?'':wayin(p))).join('')||'<div class="pad t2">No environments, so no lines.</div>')}</div></div></div>`;

D.newenv=()=>dlg('New environment',`<p class="t2">${WHATENV}</p><div class="fl"><span class="l">Name</span>${nameField()}</div>${U.envmsg?alertx('err',U.envmsg):''}`,foot('Create','mkenv'));
D.envstop=id=>dlg(`Stop ${place(id).n}?`,`<p>Its terminals close, with all that was started in them. Nothing in it is deleted.</p><p class="t2">Luna stops it only while no chat or helper in it is at work.</p>`,foot('Stop','envstop:'+id));
D.envupd=id=>dlg(`Update ${place(id).n}?`,`<p>Luna replaces its container. Its accounts, projects and folders stay.</p><p>Tools you installed outside its home folder are gone after that.</p><p class="t2">Let its chats and helpers finish first. Its terminals close.</p>`,foot('Update','envupd:'+id));
D.envdel=(id,drop)=>{const p=place(id);return dlg(`Remove ${p.n}?`,`<p>This deletes its projects, its accounts and all it holds. <b>It cannot be undone.</b></p><p class="t2">Docker volume: ${p.vol}. Its Library edits are first saved for your review.</p><button class="ck" role="checkbox" aria-checked="${!!drop}" data-a="dlg:envdel:${id}${drop?'':':1'}"><i class="cb ${drop?'on':''}"></i>Remove it even if those edits cannot be saved</button>`,foot('Remove','envdel:'+id,'danger'))};
D.envforget=id=>{const p=place(id);return dlg(`Take ${p.n} off the list?`,`<p>Luna forgets it and its list of chats. What it has in Docker stays there: container <b>luna-${p.n}</b>, volume <b>${p.vol}</b>.</p><p><b>It cannot be undone.</b> Luna cannot take it back in.</p>`,foot('Forget it','envdel:'+id,'danger'))};
