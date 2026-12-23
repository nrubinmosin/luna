/* Settings: a list whose lines say how each part stands now, one part open at a time. U.sec: which part. */
Object.assign(A,{
 sec(s){U.panel='settings';U.sec=s;U.open=true;U.nc=null;U.dlg=null},
 pref(k){DB.pref[k]=!DB.pref[k]},pset(k,v){DB.pref[k]=/^\d+$/.test(v)?+v:v},
 step(k,d){const p=DB.pref,r={scale:[80,250,10],max:[1,64,1],compact:[100,1000,50]}[k];p[k]=Math.min(r[1],Math.max(r[0],p[k]+d*r[2]))},
 addroot(p){if(p==='pc')U.toast='In Luna this opens the system folder picker.';else U.dlg={t:'browse',r:['root']}},
 delroot(p,i){DB.cxroots[p].l.splice(i,1)},cxhooks(p){DB.cxroots[p].on=!DB.cxroots[p].on},
 back2(p,c){const x=DB.cli[p][c],was=x.v;x.v=x.back;x.away=was;x.back=null;x.also=[];U.dlg=null;U.toast=`${CLI[c].n} went back to ${x.v} on ${place(p).n}.`},
 check(p,c){DB.cli[p][c].at='14:05';U.toast=`${CLI[c].n} ${DB.cli[p][c].v} is the newest on ${place(p).n}.`},
 checkall(){DB.luna.at='14:05';for(const p in DB.cli)if(DB.cli[p])for(const c of['cc','cx'])DB.cli[p][c].at='14:05';U.toast='Everything was checked.'},
});
IN.editor=v=>DB.pref.editor=v;

const stepper=(k,face)=>`<span class="step">${btn('−',`step:${k}:-1`,'','aria-label="Less"')}<span class="val" style="line-height:18px">${face}</span>${btn('+',`step:${k}:1`,'','aria-label="More"')}</span>`;
const roots=()=>Object.entries(DB.cxroots).filter(([p,r])=>r&&place(p)&&place(p).st==='on').map(([p,r])=>[place(p),r]);
const todo=()=>(DB.luna.new?1:0)+(DB.luna.old?1:0)+(DB.bad?1:0);
const SECS=[
 ['window','Window',()=>`size ${DB.pref.scale}%, sound ${DB.pref.sound?'on':'off'}`],
 ['chats','New chats',()=>`${DB.pref.wt?'in a git worktree':'in the folder itself'}, Luna tools ${DB.pref.tools?'on':'off'}`],
 ['helpers','Helpers',()=>`up to ${DB.pref.max} for each chat`],
 ['trust','Trusted folders',()=>{const n=roots().reduce((s,[,r])=>s+r.l.length,0);return n?plural(n,'folder')+' for Codex':'none'}],
 ['pc','This PC',()=>DB.pref.awake?'stays awake while sessions work':'may sleep while sessions work'],
 ['updates','Updates',()=>DB.luna.new?`Luna ${DB.luna.new} is out`:DB.bad?'a new version failed':DB.luna.old?'restart to finish the last one':`Luna ${DB.luna.v}, nothing to do`]];

const setList=()=>SECS.map(([k,t,s])=>`<button class="it ${U.sec===k?'on':''}" data-a="sec:${k}"><b>${t}</b><span>${s()}</span>${k==='updates'&&todo()?'<i class="badge att" style="font-style:normal">!</i>':''}</button>`).join('');
const head=(t,x='')=>`<div class="hd">${backb()}<h2>${t}</h2><span class="grow"></span>${x}</div>`;

const PG={
 window(){const p=DB.pref;return head('Window')+`<p class="say">Everything in the window is drawn at <b>${p.scale}%</b>. Notifications ${p.sound?'make a sound':'are silent'}.</p>`
  +card('',hr('Size of everything','Terminals too. Ctrl+= and Ctrl+- change it, Ctrl+0 goes back to 100%.',stepper('scale',p.scale+'%')+(p.scale===100?'':btn('Back to 100%','pset:scale:100','sm')))
  +hr('Sound with notifications',"The system's own notification sound.",tog(p.sound,'pref:sound','Sound with notifications'))
  +hr('Editor','Opens files from Luna, and the prompt with Ctrl+G. It has to wait until you close the file, as <b>code --wait</b> does. Empty: Notepad.',`<input class="in" style="width:150px" data-k="editor" value="${esc(p.editor)}" placeholder="Notepad" aria-label="Editor">${btn('Save','say:Saved.','sm')}`)
  +(p.gsync==='on'?hr('G-SYNC','<span class="warn">On for Luna.</span> The whole monitor can slow down and stutter while Luna is on it.',btn('Turn off','pset:gsync:off')):hr('G-SYNC','Off for Luna, as it should be.')))},
 chats(){const p=DB.pref;return head('New chats')+`<p class="say">A new chat works ${p.wt?'in <b>a git worktree of its own</b>':'<b>in the folder itself</b>'} and ${p.tools?'<b>can</b>':'<b>cannot</b>'} start helpers.</p><p class="hint">New chat shows both, to change for one chat or keep for one folder. The same in every place.</p>`
  +card('',hr('Start in a git worktree','A copy of the files for this chat alone, so that chats do not get in each other\'s way. Only in a folder in git.',tog(p.wt,'pref:wt','Start in a git worktree'))
  +hr('Give Luna tools','The chat can start helpers and talk to them. Costs about 2,500 tokens per request.',tog(p.tools,'pref:tools','Give Luna tools')))
  +card('In every chat',hr('Copy text as you select it','As set leaves it to the settings of each account.',seg([['on','On'],['off','Off'],['account','As set']],p.copy,'pset:copy')))},
 helpers(){const p=DB.pref,no=[...new Set(DB.acc.filter(a=>!a.helpers).map(full).concat(DB.closed))];return head('Helpers')+`<p class="say">One chat can have up to <b>${plural(p.max,'helper')}</b> at work at once, their own helpers included.</p>`
  +card('',hr('Helpers at work in one chat','One that waits for an answer counts too.',stepper('max',p.max))
  +hr('Shorten long conversations','Helpers and leads drop detail from a long conversation to go on. '+(p.compact?`Here at ${p.compact},000 tokens, set at their start.`:'The CLI decides when.'),seg([[0,'CLI decides'],[p.compact||400,'At a size']],p.compact,'pset:compact')+(p.compact?stepper('compact',p.compact+'k'):''))
  +hr('Accounts helpers may not use',no.length?no.join(', '):'None: they may use every account.',lk('Open Accounts','panel:accounts')))},
 trust(){const cc=DB.acc.filter(a=>a.cli==='cc');return head('Trusted folders')+`<p class="say">In a trusted folder a chat starts without asking, and the project's own settings and hooks work.</p>`
  +DB.places.map(p=>{const r=DB.cxroots[p.id];if(p.st!=='on'||!r)return card(`Codex on ${p.n}`,hr('',notup(p,'Its folders show'),wayin(p)));
   return card(`Codex on ${p.n}`,(r.l.length?r.l.map((f,i)=>hr(`<span class="path" style="font-weight:400">${esc(f)}</span>`,'and every project inside it',btn('Remove',`delroot:${p.id}:${i}`,'sm'))).join(''):'<div class="pad t2">None. Codex asks in each new project.</div>')
    +hr('Run the hooks of these projects without review',r.on?'<span class="warn">On.</span> New and changed hooks run outside the sandbox before you see them.':'Off: you review a new or changed hook in Codex first.',tog(r.on,'cxhooks:'+p.id,'Run hooks without review')),btn('Add a folder…','addroot:'+p.id,'sm'))}).join('')
  +card('Claude Code',`<div class="pad t2">Claude Code trusts one folder at a time, for one account.</div>`+cc.filter(a=>a.trust.length).map(a=>hr(full(a)+(a.at==='pc'?'':' in '+place(a.at).n),plural(a.trust.length,'folder'),lk('Open','goacc:'+a.id))).join(''))},
 pc(){const p=DB.pref;return head('This PC')+`<p class="say">This PC ${p.awake?'<b>stays awake</b>':'<b>may go to sleep</b>'} while sessions work.</p>`
  +card('',hr('Stay awake while sessions work','The same switch as in Power. What the PC does when all is done is set there, each time.',tog(p.awake,'pref:awake','Stay awake while sessions work')))
  +card('Where Luna keeps things',hr('Accounts',`<span class="path">${esc(DB.root)}</span>`,btn('Change…','root'))+hr('Library',`<span class="path">${esc(DB.lib)}</span>`,btn('Change…','say:In Luna this opens the system folder picker.')))},
 updates(){const l=DB.luna,say=[l.new&&`<b>Luna ${l.new}</b> is out. You have ${l.v}.`,DB.bad&&`<b>${CLI[DB.bad.c].n} ${DB.bad.v}</b> did not work, so Luna went back to ${DB.bad.to}.`,l.old&&`Your sessions still run on Luna <b>${l.old}</b>.`].filter(Boolean).join(" ")||(envs().some(p=>p.st!=='on')?'<b>This PC</b> is up to date.':'Everything is up to date.');
  const v=(p,c)=>{const x=DB.cli[p.id]&&DB.cli[p.id][c];if(p.st!=='on'||!x)return`<div class="ver"><b>${p.n}</b><span class="d">${ENVST[p.st]}</span><span>${wayin(p)}</span></div>`;
   if(x.none)return`<div class="ver"><b>${p.n}</b><span><span class="bad">No working copy yet.</span> <span class="d">Sessions can start once Luna has it: ${x.none}</span></span><span>${btn('Try again',`check:${p.id}:${c}`,'sm')}</span></div>`;
   return`<div class="ver"><b>${p.n}</b><span><b>${x.v}</b> <span class="d">${x.get?`· downloading ${x.get}, 42%`:`· checked at ${x.at}`}</span>${x.away?`<div class="d">${x.away} is skipped. Luna waits for the one after it.</div>`:''}${x.also.length?`<div class="d hide-s">Also kept: ${x.also.join(', ')}</div>`:''}</span><span class="fx">${x.back?btn(`Back to ${x.back}…`,`dlg:back2:${p.id}:${c}`,'sm'):''}${btn('Check',`check:${p.id}:${c}`,'sm')}</span></div>`};
  return head('Updates',btn('Check all','checkall'))+`<p class="say">${say}</p>`
  +card('Luna',hr(`Luna ${l.v}`,l.new?`${l.new} is ready to download.`:`The newest. Checked at ${l.at}.`,l.new?btn('Update…','say:In Luna the update question opens, as today.','on'):'')
  +hr('What runs your sessions',l.old?`<span class="warn">Still Luna ${l.old}.</span> Restart it to use ${l.v} everywhere.`:l.dead?'<span class="bad">Not running, so no session can work.</span>':`<span title="Process 4242">Luna's core ${l.v}, running since ${l.core}.</span>`,btn(l.dead?'Start':'Restart…',l.dead?'say:Starting.':'dlg:core',l.old||l.dead?'on':'')))
  +['cc','cx'].map(c=>card(CLI[c].n,DB.places.map(p=>v(p,c)).join(''),'<span class="hint">sessions use a new version from their next start</span>')).join('')
  +`<p class="hint">If the first sessions on a new version fail, Luna goes back to the one before by itself.${envs().length?` An environment's own updates are on its page. ${lk('Open Environments','panel:envs')}`:''}</p>`},
};
A.goacc=id=>{U.panel='accounts';U.acc=id;U.open=true};

P.settings=()=>`<div class="pn"><div class="pt"><b>Settings</b><span class="grow"></span>${btn('✕','close','sq flat','aria-label="Close"')}</div>
 <div class="two ${U.open?'open':''}"><div class="list" data-sc="list-set">${setList()}</div><div class="page" data-sc="page">${PG[U.sec]()}</div></div></div>`;

D.back2=(p,c)=>{const x=DB.cli[p][c];return dlg(`Go back to ${CLI[c].n} ${x.back}?`,`<p>On ${place(p).n}. Sessions already running keep ${x.v}; the next ones start on ${x.back}.</p><p>${x.v} is not installed again. When a newer one is out, Luna takes that.</p>`,foot('Go back',`back2:${p}:${c}`))};
D.core=()=>dlg('Restart what runs your sessions?',`<p><b>2 chats and 1 helper</b> are working. They stop now, and lose the answer they are on.</p><p>Chats come back with their history once it runs again.</p>`,foot('Restart','say:Restarted.','danger'));
