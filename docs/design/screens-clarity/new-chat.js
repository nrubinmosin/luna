/* New chat. U.nc: what is chosen in the open dialog; pick: what is picked for this chat alone. */
const start=f=>DB.keep[U.nc.place+f]||DB.pref;
const fold=()=>(DB.folders[U.nc.place]||[]).find(f=>f[0]===U.nc.folder);
const fpath=f=>f[1]+(f[1].startsWith('~')?'/':'\\')+f[0];
const under=(p,r)=>p===r||p.startsWith(r+(r.startsWith('~')?'/':'\\'));

A.newchat=()=>{U.nc={place:'pc',folder:'shop',acc:'cw',pick:{},wt:null,tools:null,trust:false};U.toast=null};
Object.assign(A,{
 ncclose(){U.nc=null},
 ncplace(p){const N=U.nc;N.place=p;N.folder=null;N.pick={};N.trust=false;N.wt=N.tools=null;const l=DB.acc.filter(a=>a.at===p);N.acc=l[0]?l[0].id:null;if(p==='pc')N.folder='shop'},
 ncfolder(f){Object.assign(U.nc,{folder:f,trust:false,wt:null,tools:null})},
 ncacc(a){if(acct(a).cli!==acct(U.nc.acc)?.cli)U.nc.pick={};else delete U.nc.pick.effort;U.nc.acc=a;U.nc.trust=false},
 ncforget(f){DB.folders[U.nc.place]=DB.folders[U.nc.place].filter(x=>x[0]!==f);if(U.nc.folder===f)U.nc.folder=null},
 set(k,v){const N=U.nc;N.pick[k]=v;if(k==='model'&&/Haiku/.test(v))delete N.pick.effort},
 unset(k){delete U.nc.pick[k];if(k==='sandbox')delete U.nc.pick.net},
 net(){U.nc.pick.net=!U.nc.pick.net},
 flip(k){const N=U.nc,s=start(N.folder);N[k]=!(N[k]??s[k]);if(N[k]===s[k])N[k]=null},
 unflip(k){U.nc[k]=null},
 keepf(){const N=U.nc,s=start(N.folder);DB.keep[N.place+N.folder]={wt:N.wt??s.wt,tools:N.tools??s.tools};N.wt=N.tools=null;U.toast=`New chats in ${N.folder} start this way from now on.`},
 nctrust(){U.nc.trust=!U.nc.trust},
 browse(){if(U.nc.place==='pc')U.toast='In Luna this opens the system folder picker.';else U.dlg={t:'browse',r:['nc']}},
 ncstart(){const a=acct(U.nc.acc);U.nc=null;U.toast=`In Luna the chat opens in a pane, on ${full(a)}.`},
});

/* What the chat would run with: [value, where it comes from]. */
function conf(a){
 const N=U.nc,s=a.set,f=CLI[a.cli].file,own=`${CLI[a.cli].n}'s own default`,un=N.unread?['','not known']:null;
 const g=(k,d,src=own)=>N.pick[k]!=null?[N.pick[k],null]:s[k]!=null&&!N.unread?[s[k],f]:un||[d,src];
 const model=a.state==='out'&&N.pick.model==null?['','known after sign-in']:g('model',a.cli==='cc'?'Opus 5.6':'gpt-6');
 const c={model,effort:/Haiku/.test(model[0])?null:!model[0]&&!N.unread&&N.pick.effort==null&&!s.effort?['',model[1]]:g('effort',a.cli==='cc'?'high':'medium',`where ${model[0]} starts`)};
 if(a.cli==='cc')c.mode=g('mode','default');
 else{c.sandbox=g('sandbox',trusted(a)||N.trust?'workspace-write':'read-only');c.approval=g('approval','on-request');c.reviewer=g('reviewer','user')}
 return c}
const word=(t,v)=>(t.find(x=>x[0]===v)||['',''])[1];
function trusted(a){const f=fold();if(!f)return'';const p=fpath(f);if(a.cli==='cc')return a.trust.includes(p)?p:'';const r=DB.cxroots[a.at];return r&&r.l.find(x=>under(p,x))||''}
const SAY={default:'asks before edits and commands',acceptEdits:'edits files by itself and asks before commands',plan:'reads and plans, and changes nothing',auto:'has Claude Code review risky actions',dontAsk:'never asks: what is not allowed already is refused',bypassPermissions:'skips every permission check',
 'read-only':'only reads files','workspace-write':'writes only inside its folder and temp','danger-full-access':'has no sandbox'};
function does(a,c){
 if(a.cli==='cc')return c.mode[0]?SAY[c.mode[0]]:`goes by permissions Luna could not read`;
 if(!c.sandbox[0])return'goes by a sandbox Luna could not read';
 if(U.nc.place!=='pc'&&c.sandbox[0]!=='danger-full-access')return'has a sandbox that Docker blocks';
 const s=SAY[c.sandbox[0]];if(c.approval[0]==='never')return s+' and never asks';if(c.sandbox[0]==='danger-full-access')return s;
 return s+(c.reviewer[0]==='auto_review'?', and asks a reviewer model for more':', and asks you for more')}
function ncsay(a,c,wt){
 const N=U.nc,f=fold(),at=N.place==='pc'?'':` of ${place(N.place).n}`;
 if(!f)return`Choose a folder for the chat on <b>${full(a)}</b>.`;
 const m=c.model[0]?`<b>${c.model[0]}</b>`:`the model ${CLI[a.cli].n} picks`,e=c.effort&&c.effort[0]?` at <b>${c.effort[0]}</b> effort`:'';
 return`A chat on <b>${full(a)}</b> in <b>${f[0]}</b>${at}${wt?', in a git worktree of its own':''}. It runs ${m}${e} and <b>${does(a,c)}</b>.`}

const KEY={cc:{model:'model',effort:'effortLevel',mode:'permissions.defaultMode'},cx:{model:'model',effort:'model_reasoning_effort',sandbox:'sandbox_mode',approval:'approval_policy',reviewer:'approvals_reviewer'}};
/* where a value comes from, under the CLI's own key; or the way back from a pick */
const src=(a,k,v)=>{if(v[1]!==null)return`<span class="hide-s" title="${KEY[a.cli][k]}, ${v[1]}">${v[1]===CLI[a.cli].file?`${KEY[a.cli][k]} in ${v[1]}`:v[1]}</span>`;
 const p=U.nc.pick[k];delete U.nc.pick[k];const was=conf(a)[k];U.nc.pick[k]=p;return`<span class="hide-s">Just for this chat</span>${lk(was&&was[0]?`Back to ${was[0]}`:'Back to as set','unset:'+k)}`};
const row=(l,c,s='')=>`<div class="hw"><span class="l">${l}</span><span class="hc">${c}</span><span class="hs">${s}</span></div>`;
const choice=(k,t,v,no)=>menu('nc'+k,v?`<b>${v}</b><span class="m">${word(t,v)}</span>`:'<b>As the file has it</b>',t.map(([x,d])=>mi(`<b>${x}</b>`,`set:${k}:${x}`,no&&no(x)?'Docker blocks it here':d,no&&no(x)?'disabled':'')).join(''));

function how(a,c,wt,git){
 const N=U.nc,M=MODELS[a.cli],s=start(N.folder),env=N.place!=='pc';
 const models=menu('ncmodel',c.model[0]?`<b>${c.model[0]}</b>`:'<b>Default</b>',M.filter(m=>!m[1]).map(m=>mi(`<b>${m[0]}</b>`,'set:model:'+m[0],m[0]===c.model[0]?'✓':'')).join('')+'<div class="sub">Older</div>'+M.filter(m=>m[1]).map(m=>mi(`<b>${m[0]}</b>`,'set:model:'+m[0])).join(''));
 let h=row('Model',models,src(a,'model',c.model));
 h+=c.effort?row('Effort',seg(EFFORT[a.cli].map(e=>[e,e]),c.effort[0],'set:effort'),src(a,'effort',c.effort)):row('Effort',`<span class="t2">Haiku takes no effort level.</span>`);
 if(a.cli==='cc')h+=row('Permissions',choice('mode',MODE,c.mode[0]),src(a,'mode',c.mode));
 else{
  h+=row('Sandbox',choice('sandbox',SANDBOX,c.sandbox[0],env?x=>x!=='danger-full-access':null)+(N.pick.sandbox==='read-only'?tick('Commands reach the network',N.pick.net,'net','network.enabled'):''),src(a,'sandbox',c.sandbox));
  h+=row('Asking',choice('approval',APPROVAL,c.approval[0]),src(a,'approval',c.approval));
  h+=row('Who answers',choice('reviewer',REVIEWER,c.reviewer[0]),src(a,'reviewer',c.reviewer))}
 const from=k=>N[k]!=null?`<span class="hide-s">Just for this chat</span>${lk('Back','unflip:'+k)}${lk('Keep for '+N.folder,'keepf')}`:N.folder?(DB.keep[N.place+N.folder]?`<span class="hide-s">as kept for ${N.folder}</span>`:`<span class="hide-s">as in Settings</span>`):'';
 h+=row('Git worktree',!N.folder?'<span class="t2">Depends on the folder.</span>':git?tick('A copy of the files, for this chat alone',wt,'flip:wt'):'<span class="t2">notes is not in git: the chat works in the folder itself.</span>'.replace('notes',N.folder),git?from('wt'):'');
 h+=row('Luna tools',tick('Can start helpers',N.tools??s.tools,'flip:tools','costs about 2,500 tokens per request'),from('tools'));
 return`<div class="card how">${h}</div>`}

const used=a=>{if(a.state==='out')return'<span class="bad">not signed in</span>';if(a.state==='no')return'<span class="bad">refused</span>';const t=top1(a);if(!t)return'limits not known';return t.pct>=100?`<span class="bad">${LIM[t.k]} used up</span>`:`<span class="${t.pct>=70?'warn':''}">${t.pct}% of its ${OF[t.k]} used</span>`};

function newChat(){
 const N=U.nc,pl=place(N.place),accs=DB.acc.filter(a=>a.at===N.place),fs=DB.folders[N.place]||[],a=acct(N.acc),many=DB.places.length>1;
 const pn=p=>p.n+(p.st==='on'?'':' · '+ENVST[p.st].replace('…',''));
 const where=!many?'':`<div class="where"><b>Where</b>${DB.places.length>4?menu('ncwhere',`<b>${pn(pl)}</b>`,DB.places.map(p=>mi(pn(p),'ncplace:'+p.id)).join('')):seg(DB.places.map(p=>[p.id,pn(p)]),N.place,'ncplace')}</div>`;
 const wrap=(body,foot,c='')=>`<div class="scrim"><div class="dlg nc ${c}" role="dialog" aria-label="New chat"><div class="dh"><b>New chat</b><span class="grow"></span>${btn('✕','ncclose','sq flat','aria-label="Close"')}</div><div class="db" data-sc="nc">${body}</div><div class="df">${foot}</div></div></div>`;
 const no=(why,b='')=>`<span class="grow t2">${why}</span>${b}${btn('Cancel','ncclose')}${btn('Start chat','ncstart','on','disabled')}`;
 if(pl.st==='off')return wrap(where+`<div class="blank"><div><b>${pl.n}</b> is stopped.</div><div class="t2" style="font-size:12px">Its folders and accounts show once it runs.</div>${btn('Start '+pl.n,'envstart:'+pl.id,'on')}</div>`,no(''),'fold');
 if(pl.st==='start')return wrap(where+`<div class="blank"><div><b>${pl.n}</b> is starting…</div><div class="t2" style="font-size:12px">This takes up to a minute. You can choose another place meanwhile.</div>${lk('Show it running (mockup)','envok:'+pl.id)}</div>`,no(''),'fold');
 if(pl.st==='err')return wrap(where+alertx('err',`${pl.n} did not start. ${pl.err}`,btn('Try again','envstart:'+pl.id,'sm')+btn('Open '+pl.n,'env:'+pl.id,'sm'))+`<div class="blank"><div class="t2">No chat was made. You can choose another place.</div></div>`,no(''),'fold');
 if(pl.st!=='on')return wrap(where+alertx('',`${pl.n}: ${ENVST[pl.st]}.`,btn('Open '+pl.n,'env:'+pl.id,'sm'))+`<div class="blank"><div class="t2">You can choose another place meanwhile.</div></div>`,no(''),'fold');
 if(!accs.length)return wrap(where+`<div class="blank"><div>A chat runs on an account. ${pl.id==='pc'?'You have':pl.n+' has'} none yet.</div><div class="fx">${btn('Add a Claude Code account','addacc:cc:'+pl.id,'on')}${btn('Add a Codex account','addacc:cx:'+pl.id,'on')}</div></div>`,no(''),'fold');
 const f=fold(),git=f&&f[2],s=start(N.folder),wt=!!git&&(N.wt??s.wt),c=conf(a),tr=trusted(a),gone=N.gone&&f&&f[0]===N.gone,needs=a.cli==='cc'&&wt&&!tr&&!N.trust&&f;
 const t=top1(a),al=[];
 if(N.err)al.push(alertx('err',`The chat was not made: ${N.err}`));
 if(gone)al.push(alertx('err',`${esc(fpath(f))} is not there any more.`,btn('Forget it','ncforget:'+f[0],'sm')));
 if(a.state==='out')al.push(alertx('',`${full(a)} is not signed in. The chat would open on ${CLI[a.cli].n}'s own sign-in.`,btn('Sign in','signin:'+a.id,'sm')));
 if(a.state==='no')al.push(alertx('err',`${CLI[a.cli].who} refuses ${full(a)}: ${a.why}`,btn('Sign in again','signin:'+a.id,'sm')));
 if(t&&t.pct>=100)al.push(alertx('',`${full(a)} has used up its ${LIM[t.k]}. A chat on it can work again ${t.when}.`));
 if(needs&&!gone)al.push(alertx('',`${full(a)} does not trust ${f[0]} yet. A worktree needs that first.`,btn('Trust it','nctrust','sm')+btn('No worktree','flip:wt','sm')));
 if(N.unread)al.push(alertx('',`Luna cannot read ${CLI[a.cli].file} of ${full(a)}. ${CLI[a.cli].n} still goes by it for all you do not pick here.`,btn('Open it','edit:'+a.id,'sm')));
 if(a.cli==='cx'&&N.place!=='pc'&&c.sandbox[0]!=='danger-full-access')al.push(alertx('',`Docker blocks Codex's sandbox in ${pl.n}. Only danger-full-access can run there.`,btn('Use no sandbox','set:sandbox:danger-full-access','sm')));
 const trust=!f?'':tr?(a.cli==='cc'?`<span class="t2">${full(a)} trusts this folder.</span>`:`<span class="t2">Codex trusts this folder: it is in ${esc(tr)}.</span>`):a.cli==='cc'?tick(`Trust it on ${full(a)}`,N.trust,'nctrust','<span class="hide-s">otherwise it asks in the chat</span>'):tick('Trust it for this chat',N.trust,'nctrust','<span class="hide-s">otherwise it asks in the chat</span>');
 const pair=`<div class="pair"><div class="pick"><div class="h">Folder<span class="grow"></span>${btn('Browse…','browse','sm')}</div><div class="list" data-sc="list-f">${fs.length?fs.map(x=>`<div class="lnw"><button class="ln2 ${N.folder===x[0]?'on':''}" data-a="ncfolder:${x[0]}" title="${esc(fpath(x))}"><b>${x[0]}</b><span class="p e">${esc(x[1])}</span>${x[3]?`<span class="r hide-s">${plural(x[3],'chat')}</span>`:''}</button>${x[3]?'':btn('✕','ncforget:'+x[0],'sq sm flat x',`aria-label="Forget ${x[0]}" title="Take ${x[0]} off this list. The folder stays."`)}</div>`).join(''):`<div class="gh" style="font-weight:400">No folders yet. Browse to one to work in.</div>`}</div><div class="under">${trust}</div></div>
 <div class="pick"><div class="h">Account<span class="grow"></span>${btn("Add account…","addacc:cc:"+pl.id,"sm")}</div><div class="list" data-sc="list-a">${accs.map(x=>`<button class="ln2 ${N.acc===x.id?'on':''}" data-a="ncacc:${x.id}">${badge(x)}<b class="e">${x.name}</b><span class="r">${used(x)}</span></button>`).join('')}</div><div class="under t2">${t?`Its ${OF[t.k]} start${t.k==='5 hours'?'':'s'} over ${t.when}.`:''}</div></div></div>`;
 const why=!f?'Choose a folder.':gone?'Choose another folder.':a.state==='no'?'Choose another account.':needs?'Trust the folder, or do without the worktree.':'';
 return wrap(`<p class="say">${ncsay(a,c,wt)}</p>${al.join('')}${where}${pair}${how(a,c,wt,git)}`,`<span class="grow t2">${why}</span>${btn('Cancel','ncclose')}${btn('Start chat','ncstart','on',why?'disabled':'')}`)}

/* The folder browser of an environment, for New chat and for Settings. */
const DIRS={'~/projects':['api','docs','shop'],'~/projects/docs':['guide'],'~':['projects']};
D.browse=(back,at='~/projects',make)=>{const up=at==='~'?'':at.split('/').slice(0,-1).join('/')||'~';
 return dlg('Choose a folder in dev-box',`<div class="fx" style="margin-bottom:8px"><input class="in grow" value="${at}" aria-label="Folder path">${btn('Go','say:Goes to the path typed.')}${btn('Up',`dlg:browse:${back}:${up}`,'',up?'':'disabled')}${btn('New folder',`dlg:browse:${back}:${at}:1`)}</div>
 ${make?`<div class="fx" style="margin-bottom:8px"><input class="in grow" placeholder="Name of the new folder" aria-label="Name of the new folder">${btn('Create folder',`usedir:${back}:${at}/new`)}</div>`:''}
 <div class="list" style="width:auto;height:150px">${(DIRS[at]||[]).map(d=>`<button class="ln2" data-a="dlg:browse:${back}:${at}/${d}"><b>${d}</b><span class="r">open</span></button>`).join('')||'<div class="gh" style="font-weight:400">No folders in here.</div>'}</div>`,foot(`Use ${at}`,`usedir:${back}:${at}`))};
A.usedir=(back,p)=>{const i=p.lastIndexOf('/'),n=p.slice(i+1),d=p.slice(0,i);U.dlg=null;
 if(back==='nc'){if(!DB.folders.dev.some(f=>fpath(f)===p))DB.folders.dev=[...DB.folders.dev,[n,d,0,0]].sort((x,y)=>x[0].localeCompare(y[0]));A.ncfolder(n)}else DB.cxroots.dev.l.push(p)};
