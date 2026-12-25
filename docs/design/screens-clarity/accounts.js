/* Accounts: a list by place, one page per account. U.acc: an account's id, or share:<place>:<cli>, or closed:<name>. */
const pcAcc=()=>DB.acc.filter(a=>a.at==='pc');
Object.assign(A,{
 acc(...id){U.acc=id.join(':');U.open=true;U.toast=null},
 addacc(cli,at){U.dlg={t:'add',r:[cli,at,U.dlg&&U.dlg.t==='add'?U.dlg.r[2]||'':'']}},
 mkacc(cli,at){const n=(U.dlg.r[2]||'').trim();if(!n){U.dlg.r[3]='Give the account a name.';return}
  if(/[. ]$|[\\/:*?"<>|]/.test(n)){U.dlg.r[3]='A name cannot hold \\ / : * ? " < > | or end in a dot or a space.';return}
  if(DB.acc.some(a=>a.cli===cli&&a.at===at&&a.name===n)){U.dlg.r[3]=`${CLI[cli].p}/${n} is there already.`;return}
  const id='n'+DB.acc.length;DB.acc.push(acc(id,cli,n,at,{state:'out'}));if(!U.nc){U.panel='accounts';A.acc(id)}else if(U.nc.place===at)U.nc.acc=id;A.signin(id)},
 signin(id){U.dlg={t:'signin',r:[id]}},
 signed(id){const a=acct(id);a.state='in';a.plan=a.plan||(a.cli==='cc'?'Pro':'Plus');a.mail=a.mail||a.name+'@example.com';if(!a.lim.length)a.lim=[L('5 hours',0,'five hours after the first message'),L('Week',4,'Wednesday at 09:00')];U.dlg=null;U.toast=`${full(a)} is signed in.`;
  if(a.at!=='pc'&&pcAcc().some(x=>x.cli===a.cli)&&!Object.keys(a.set).length)a.offer=true},
 refresh(id){const a=acct(id);if(a.state==='unread'){a.state='in'}a.read='14:06';U.toast=`The limits of ${full(a)} were read again.`},
 helpers(id){const a=acct(id),v=!a.helpers;DB.acc.filter(x=>full(x)===full(a)).forEach(x=>x.helpers=v)},
 unclose(n){DB.closed=DB.closed.filter(x=>x!==n);U.acc='cw';U.toast=`Helpers and leads may use ${n} again.`},
 edit(id,m='ok'){U.dlg={t:'edit',r:[id,m]}},
 rename(id){U.dlg={t:'rename',r:[id,acct(id).name,'take']}},
 dorename(id){const a=acct(id),n=U.dlg.r[1].trim();if(n)a.name=n;U.dlg=null;U.toast=`Renamed to ${full(a)}.`},
 delacc(id){DB.acc=DB.acc.filter(a=>a.id!==id);for(const p in DB.share)for(const c in DB.share[p])if(DB.share[p][c]===id)DB.share[p][c]=null;U.dlg=null;U.acc=(pcAcc()[0]||{}).id||null;U.open=false},
 paste(id,step='from',from=''){U.dlg={t:'paste',r:[id,step,from,U.dlg&&U.dlg.t==='paste'?U.dlg.r[3]:{model:1,effort:1}]}},
 pasteset(k){const s=U.dlg.r[3];s[k]=!s[k]},pasteall(){U.dlg.r[3]={model:1,effort:1,lang:1}},pastenone(){U.dlg.r[3]={}},
 pasted(id){acct(id).offer=false;U.dlg=null;U.toast='Settings copied. They hold for sessions started from now on.'},
 nooffer(id){acct(id).offer=false},
 share(p,c,id){DB.share[p][c]=id||null},auto(){DB.auto=!DB.auto},
 copynow(p,c){DB.shared[p]=`Copied to ${plural(DB.acc.filter(a=>a.at===p&&a.cli===c&&a.id!==DB.share[p][c]).length,'account')} just now.`},
 untrust(id,i){const a=acct(id),p=a.trust[i];a.trust.splice(i,1);U.toast=`${full(a)} asks again before it works in ${p}.`},
 root(){U.dlg={t:'root',r:[]}},
});
IN.add=v=>{U.dlg.r[2]=v;U.dlg.r[3]=''};IN.ren=v=>U.dlg.r[1]=v;

const state=a=>a.state==='out'?'not signed in':a.state==='no'?`refused by ${CLI[a.cli].who}`:a.state==='unread'?'limits not known':(t=>t.pct>=100?`${LIM[t.k]} used up`:`${a.plan} · ${t.pct}% of its ${OF[t.k]} used`)(top1(a));
function accsay(a){const n=`<b>${full(a)}</b>`,t=top1(a);
 if(a.state==='out')return`${n} is not signed in, so no chat or helper can work on it.`;
 if(a.state==='no')return`${CLI[a.cli].who} refuses ${n}: ${a.why}`;
 if(a.state==='unread')return`${n} is signed in on ${a.plan}. How much of it is used is not known.`;
 if(t.pct>=100)return`${n} has used up its ${LIM[t.k]}. It can work again ${t.when}.`;
 if(t.pct>=70)return`${n} is close to its ${LIM[t.k]}: ${t.pct}% is used. It starts over ${t.when}.`;
 return`${n} has room: ${t.pct}% of its ${OF[t.k]} is used.`}

function accList(){let h='';
 for(const p of DB.places){const l=DB.acc.filter(a=>a.at===p.id);
  h+=DB.places.length>1||!l.length?`<div class="gh">${p.n}${p.st==='on'?'':`<span class="t2" style="font-weight:400">${ENVST[p.st]}</span>${p.st==='off'?lk('Start','envstart:'+p.id):trouble(p)?lk('Open','env:'+p.id):''}`}</div>`:'';
  if(p.st!=='on'){if(p.st==='off')h+=`<div class="gh" style="font-weight:400;padding-top:0">Its accounts show once it runs.</div>`;continue}
  if(!l.length)h+=`<div class="gh" style="font-weight:400;padding-top:0">${p.id==='pc'&&U.rootbad?'Their folder cannot be opened.':'No accounts yet.'}</div>`;
  l.forEach(a=>{const t=top1(a),bad=a.state==='out'||a.state==='no';h+=`<button class="it ${U.acc===a.id?'on':''} ${!bad&&t?'has':''}" data-a="acc:${a.id}"><b>${full(a)}</b><span>${state(a)}</span>${bad?'<i class="badge att" style="font-style:normal">!</i>':t&&a.state==='in'?`<span class="meter mini"><i class="${tone(t.pct)}" style="width:${t.pct}%"></i></span>`:''}</button>`});
  for(const c of['cc','cx'])if(l.filter(a=>a.cli===c).length>1){const from=acct(DB.share[p.id][c]),k=`share:${p.id}:${c}`;h+=`<button class="it ${U.acc===k?'on':''}" data-a="acc:${k}"><b>Shared settings, ${CLI[c].n}</b><span>${from?`the others copy ${full(from)}`:'off: each has its own'}</span></button>`}
 }
 if(DB.closed.length)h+=`<div class="gh">Names without an account</div>`+DB.closed.map(n=>`<button class="it ${U.acc==='closed:'+n?'on':''}" data-a="acc:closed:${n}"><b>${n}</b><span>kept from helpers</span></button>`).join('');
 return h}
const backb=()=>`<span class="back">${btn('‹ List','back')}</span>`;

function limits(a){if(a.state==='out'||a.state==='no'&&!a.lim.length)return'';
 const re=btn('Refresh','refresh:'+a.id,'sm');
 if(a.state==='unread')return card('Limits',`<div class="pad"><span class="bad">Not read:</span> ${CLI[a.cli].who} did not answer in time.</div>`,re);
 return card('Limits',`<div class="lim">${a.lim.map(l=>`<span>${l.k}</span><span class="meter"><i class="${tone(l.pct)}" style="width:${l.pct}%"></i></span><span class="pc">${l.pct}%</span><span class="w">starts over ${l.when.replace(/ at /,' ').replace('today ','')}</span>`).join('')}</div>`,`<span class="hint">read at ${a.read}</span>`+re)}

function accPage(a){
 const c=CLI[a.cli],copy=acct(DB.share[a.at][a.cli]),src=copy&&copy.id===a.id,others=DB.acc.filter(x=>x.at===a.at&&x.cli===a.cli).length-1,pc=a.at==='pc';
 let h=`<div class="hd">${backb()}<h2>${full(a)}</h2>${badge(a)}<span class="grow"></span>${menu('accmore','More',mi('Rename…','rename:'+a.id)+mi('Delete…','dlg:delacc:'+a.id),'btn','right')}</div>
 <p class="say">${accsay(a)}</p>`;
 if(a.state==='out')h+=`<div class="fx" style="margin:2px 0 10px">${btn('Sign in','signin:'+a.id,'on')}<span class="t2">Opens ${c.n}'s own sign-in here.</span></div>`;
 else if(a.state==='no')h+=`<div class="fx" style="margin:2px 0 10px">${btn('Sign in again','signin:'+a.id,'on')}<span class="t2">Settle it with ${c.who} first. Luna uses the account again once a prompt there is answered.</span></div>`;
 else h+=`<p class="hint">${a.plan} plan, ${a.mail}${pc?'':`, in ${lk(place(a.at).n,'env:'+a.at)}`}.</p>`;
 if(a.offer)h+=alertx('info',`Copy the ${c.n} settings of an account on This PC?`,btn('Choose…','paste:'+a.id,'sm')+btn('Not now','nooffer:'+a.id,'sm'));
 h+=limits(a);
 h+=card('',hr('Helpers and leads may use it',`Your own chats always can. Goes by name, so it holds in every place.`,tog(a.helpers,'helpers:'+a.id,'Helpers and leads may use it')));
 h+=card('Settings',hr(c.file,src?`The other ${c.n} accounts copy it${DB.auto?' at every start':''}.`:copy?`A copy of ${full(copy)}, made ${DB.auto?'anew at every start':'when you press Copy now'}. Change it there.`:'Its own, shared with no other account.',(copy&&!src?lk('Open '+full(copy),'acc:'+copy.id):'')+btn('Edit…','edit:'+a.id))
  +hr('Copy from another account','Once, and only the settings you tick.',btn('Choose…','paste:'+a.id)));
 h+=card('Hooks',(a.hooks.length?a.hooks.map(([t,b])=>hr(t,b==='script'?'<span class="bad">Its script is missing, so it does nothing.</span>':b==='review'?'<span class="warn">Codex waits for your review before it runs.</span>':'',lk('Open in Library','say:In Luna this opens the hook in the Library.'))).join(''):`<div class="pad t2">None. A hook runs a command of yours when something happens in a session.</div>`),btn('Add…','say:In Luna this opens New hook in the Library, for this account.','sm'));
 if(a.cli==='cx')h+=card('Trusted folders',hr('Set once for all Codex accounts here',DB.cxroots[a.at]?esc(DB.cxroots[a.at].l.join(', ')):'',lk('Open in Settings','sec:trust')));
 else h+=card('Trusted folders',a.trust.length?a.trust.map((p,i)=>hr(`<span class="path" style="font-weight:400">${esc(p)}</span>`,'',btn('Remove',`untrust:${a.id}:${i}`,'sm'))).join(''):`<div class="pad t2">None. ${c.n} asks in each new folder, or tick it in New chat.</div>`,a.trust.length?'<span class="hint">works here without asking first</span>':'');
 return h+`<p class="hint path">Its folder: ${esc(folderOf(a))}</p>`}

function sharePage(p,c){const from=acct(DB.share[p][c]),l=DB.acc.filter(a=>a.at===p&&a.cli===c),n=CLI[c].n;
 const pick=menu('share',`<b>${from?full(from):'no account'}</b>`,mi('No account',`share:${p}:${c}:`,'each keeps its own')+l.map(a=>mi(full(a),`share:${p}:${c}:${a.id}`)).join(''));
 return`<div class="hd">${backb()}<h2>Shared settings, ${n}</h2></div>
 <div class="say">${from?`The other ${n} accounts on ${place(p).n} copy ${pick}`:`Every ${n} account on ${place(p).n} has settings of its own. Copy ${pick}`}</div>
 <p class="hint">${c==='cc'?'Copied: settings.json. Sign-ins stay each account\'s own.':'Copied: config.toml. Sign-ins, trusted projects and hooks stay each account\'s own.'}</p>
 ${from?card('',hr('Copy at every start','What you change in a copy is then replaced. One choice for Claude Code and Codex.',tog(DB.auto,'auto','Copy at every start'))+hr('Copy now',DB.shared[p]||'Not copied yet.',btn('Copy now',`copynow:${p}:${c}`)))
 +card('Who copies',l.filter(a=>a!==from).map(a=>hr(full(a),a.state==='out'?'not signed in, copied all the same':'',lk('Open','acc:'+a.id))).join('')):''}`}
const closedPage=n=>`<div class="hd">${backb()}<h2>${n}</h2></div><p class="say">No account here is called <b>${n}</b>, but helpers and leads are still kept from that name.</p><p class="hint">It would hold for a new account of that name, in every place.</p><div>${btn('Let them use the name','unclose:'+n)}</div>`;

const emptyAcc=()=>`<div class="page pad"><div class="empty"><h2>No accounts yet</h2><p class="say" style="font-size:12px">An account is one sign-in to Claude Code or Codex. Every chat runs on one. Add as many as you have, and choose per chat.</p><div class="card">${hr('Claude Code','For a Claude subscription or an Anthropic Console account.',btn('Add account…','addacc:cc:pc','on'))}${hr('Codex','For a ChatGPT plan or an OpenAI API account.',btn('Add account…','addacc:cx:pc','on'))}</div><p class="hint">Signed in elsewhere on this PC already? Point Luna to that folder: ${lk('Accounts folder…','root')}</p></div></div>`;

P.accounts=()=>{
 const id=U.acc||(DB.acc[0]||{}).id,none=!DB.acc.length;U.acc=id;
 const pg=!id?'':id.startsWith('share:')?sharePage(...id.split(':').slice(1)):id.startsWith('closed:')?closedPage(id.slice(7)):acct(id)?accPage(acct(id)):'';
 const rootm=menu('rootm','<span class="hide-s">Accounts folder</span><span class="show-s">Folder</span>',`<div class="sub path">${esc(DB.root||'E:\\Luna\\accounts')}</div>`+mi('Choose another…','root')+mi("Use Luna's own",'say:Already the one in use.'),'btn','right');
 return`<div class="pn"><div class="pt"><b>Accounts</b><span class="grow"></span>${none?'':btn('Add account…','addacc:cc:pc','on')}${rootm}${btn('✕','close','sq flat','aria-label="Close"')}</div>
 ${U.rootbad?alertx('err',`The accounts folder ${esc(DB.root)} cannot be opened. Its drive may be off.`,btn('Try again','rootok','sm')+btn('Choose another…','root','sm')).replace('class="alert','class="al alert'):''}
 ${none?emptyAcc():`<div class="two ${U.open?'open':''}"><div class="list" data-sc="list-acc">${accList()}</div><div class="page" data-sc="page">${pg}</div></div>`}</div>`};
A.rootok=()=>{U.rootbad=false;const k=fresh();DB.acc=k.acc;U.acc='cw'};

/* ---------- questions and windows ---------- */
D.add=(cli,at,name,err)=>{const on=DB.places.filter(p=>p.st==='on');
 return dlg('Add an account',`<div class="fl"><span class="l">For</span><span>${seg([['cc','Claude Code'],['cx','Codex']],cli,`addcli`)}</span>
 ${DB.places.length>1?`<span class="l">Where</span><span>${seg(on.map(p=>[p.id,p.n]),at,'addat')}</span>`:''}
 <span class="l">Name</span><input class="in" data-k="add" value="${esc(name)}" placeholder="Your own word for it, such as work" aria-label="Account name"></div>
 ${err?alertx('err',esc(err)):`<p class="t2 path">Luna makes the folder ${esc(folderOf({cli,at,name:name||'<name>'}))} for it. Next you sign in.</p>`}`,foot('Add and sign in',`mkacc:${cli}:${at}`))};
A.addcli=c=>U.dlg.r[0]=c;A.addat=p=>U.dlg.r[1]=p;
D.signin=id=>{const a=acct(id),dev=a.cli==='cx'&&a.at!=='pc';
 return dlg(`Sign in ${full(a)}`,`<p>${dev?`Open the link in your browser and enter the code. It holds for 15 minutes. If the page refuses codes, allow device code sign-in in your ChatGPT security settings.`:a.cli==='cc'?`Your browser opens. If it shows you a code, paste it below. This window closes by itself.`:`Your browser opens. Finish there. This window closes by itself.`}</p>
 <div class="termbox">${dev?`Open this link in your browser and sign in:\n\n  https://example.com/device\n\nEnter this one-time code (expires in 15 minutes)\n\n  ABCD-12345`:a.cli==='cc'?`Browser didn't open? Use the link below to sign in:\n\n  https://example.com/oauth/authorize?code=true\n\nPaste code here if prompted > ▏`:`Starting local login server on http://localhost:1455\n\nIf your browser did not open, go to this link:\n\n  https://example.com/oauth/authorize`}</div>`,`<span class="grow t2">This is ${CLI[a.cli].n}'s own sign-in.</span>${lk('Signed in (mockup)','signed:'+id)}${btn('Cancel','closedlg')}`)};
D.rename=(id,name,rule)=>{const a=acct(id),ruled=a.id==='cw';
 return dlg(`Rename ${full(a)}`,`<div class="fl"><span class="l">New name</span><input class="in" data-k="ren" value="${esc(name)}" aria-label="New name"></div>
 <p class="t2">Its folder is renamed, and its chats go with it. Close the chats and helpers on it first.</p>
 ${ruled?`<p>The Library gives 4 things to <b>${full(a)}</b> by name.</p>${[['take',`Give them to the new name`,'In every place that has an account of that name.'],['leave',`Leave them with ${full(a)}`,'The renamed account no longer gets them.']].map(([v,t,d])=>`<button class="opt2" role="radio" aria-checked="${rule===v}" data-a="rule:${v}"><i class="rd ${rule===v?'on':''}"></i><span>${t}<span class="d">${d}</span></span></button>`).join('')}`:''}`,foot('Rename','dorename:'+id,'on',name.trim()&&name!==a.name?'':'disabled'))};
A.rule=v=>U.dlg.r[2]=v;
D.delacc=id=>{const a=acct(id);return dlg(`Delete ${full(a)}?`,`<p>This deletes the folder ${esc(folderOf(a))} with its sign-in and settings. <b>It cannot be undone.</b></p>${a.chats.length?`<p>${plural(a.chats.length,'chat')} run on it: ${a.chats.join(', ')}. They cannot start until you give them another account.</p>`:''}<p class="t2">The account at ${CLI[a.cli].who} stays, and other PCs stay signed in.</p>`,foot('Delete','delacc:'+id,'danger'))};
D.root=()=>dlg('Choose another accounts folder?',`<p>Luna then lists the accounts it finds in the new folder: Claude Code's in <b>anthropic</b>, Codex's in <b>openai</b>.</p><p>It moves nothing. To keep the accounts you have, move their folders there first. Running sessions stay where they are.</p><p class="t2 path">Now: ${esc(DB.root)}</p>`,foot('Choose…','say:In Luna this opens the system folder picker.'));

const JSON1=a=>a.cli==='cc'?`{
  "model": "claude-opus-5-6",
  "effortLevel": "high",
  "permissions": {
    "defaultMode": "default",
    "deny": ["Read(./.env)"]
  },
  "includeCoAuthoredBy": false
}`:`model = "gpt-6"
sandbox_mode = "workspace-write"
approval_policy = "on-request"

[features]
hooks = true`;
D.edit=(id,m)=>{const a=acct(id),copy=acct(DB.share[a.at][a.cli]),t=m==='bad'?JSON1(a).replace('"high",','"high"'):JSON1(a),n=t.split('\n').length,kept=m==='kept',ro=m==='draft';
 const top=m==='conflict'?alertx('','The file changed on disk since you opened it.',btn('Reload','edit:'+id,'sm')+btn('Overwrite','say:Asks once more, then writes your text.','sm')+btn('Copy my text','say:Copied.','sm'))
  :kept?alertx('info','Text you did not save last time is kept.',btn('Look at it',`edit:${id}:draft`,'sm'))
  :ro?alertx('info','This is the kept text. The file itself is unchanged.',btn('Copy it','say:Copied.','sm')+btn('Throw it away','edit:'+id,'sm')+btn('Back to the file','edit:'+id,'sm'))
  :copy&&copy.id!==id&&DB.auto?alertx('',`The next start replaces this file with the one of ${full(copy)}.`,btn(`Edit that one`,'edit:'+copy.id,'sm')):'';
 const st=m==='bad'?'<span class="bad">Line 4, column 3: a comma is missing before this.</span>':m==='conflict'?'<span class="warn">Not saved</span>':ro?'Read only':`<span class="good">Valid</span>, ${n} lines`;
 return dlg(`${CLI[a.cli].file} of ${full(a)}`,`${top?`<div style="margin-bottom:8px">${top}</div>`:''}<div class="ed"><div class="eb"><div class="gut">${t.split('\n').map((_,i)=>i+1).join('\n')}</div><textarea class="src" spellcheck="false" aria-label="Settings text" ${ro?'readonly':''}>${esc(t)}</textarea></div><div class="stl"><span>${st}</span><span class="grow"></span><span class="hide-s">Ln 1, Col 1 · UTF-8 · LF</span></div></div>`,
 `${btn('Check','say:The text is checked, not saved.','','title="Is the text valid?"')}${btn('Format','say:The text is laid out evenly.')}${btn('Reload','edit:'+id)}<span class="grow t2"><span class="hide-s">Holds for sessions started after you save.</span></span>${btn('Close','closedlg')}${m==='bad'?btn('Save…','dlg:savebad:'+id,'on'):btn('Save','say:Saved. Sessions started from now on use it.','on',ro?'disabled':'title="Ctrl+S"')}`,'max')};
D.savebad=id=>dlg('Save a file that is not valid?',`<p>Line 4, column 3: a comma is missing before this.</p><p>${CLI[acct(id).cli].n} may refuse to start with it.</p>`,`<span class="grow"></span>${btn('Go back',`edit:${id}:bad`)}${btn('Save anyway','say:Saved as it is.','danger')}`);

const SETS=[['model','model','opus','claude-opus-5-6','new',''],['effort','effortLevel','not set','high','new',''],['lang','language','english','english','same',''],['env','env.ANTHROPIC_BASE_URL','not set','https://proxy.example.com','new','It can send the account\'s traffic elsewhere.'],['key','env.API_TOKEN','not set','hidden','new','A secret: its value is not shown.'],['deny','permissions.deny','not set','E:\\Secrets\\**','no','It holds a Windows path, which dev-box does not have.']];
D.paste=(id,step,from,s)=>{const a=acct(id),f=acct(from),src=DB.acc.filter(x=>x.cli===a.cli&&x.id!==id&&place(x.at).st==='on');
 const T=`Copy settings into ${full(a)}<span class="steps">${{from:'1 of 3',pick:'2 of 3',look:'3 of 3'}[step]}</span>`;
 if(step==='from')return dlg(T,`<p>From which ${CLI[a.cli].n} account?</p>${src.map(x=>`<button class="ln2" data-a="paste:${id}:pick:${x.id}"><b>${full(x)}</b><span class="p">${place(x.at).n}</span><span class="r">›</span></button>`).join('')||`<p class="t2">There is no other ${CLI[a.cli].n} account to copy from.</p>`}`,`<span class="grow"></span>${btn('Cancel','closedlg')}`);
 const n=Object.values(s).filter(Boolean).length;
 if(step==='pick')return dlg(T,`<p>Tick what to copy from <b>${full(f)}</b>.</p><div class="fx" style="gap:14px;margin-bottom:4px">${lk('Tick all that are safe','pasteall')}${lk('Clear all','pastenone')}</div><div class="well">${SETS.map(([k,key,,v,st,why])=>`<div class="pst">${tick(`<b>${key}</b>`,s[k],'pasteset:'+k,'',st==='no'||st==='same'?'disabled':'')}<span class="t2">${{new:'differs',same:'the same already',no:'cannot be copied'}[st]}</span><span class="v">${st==='same'?'':esc(why||v)}</span></div>`).join('')}</div>`,
  `${btn('‹ Back',`paste:${id}`)}<span class="grow"></span>${btn('Cancel','closedlg')}${btn(n?`Review ${n}`:'Review',`paste:${id}:look:${from}`,'on',n?'':'disabled')}`);
 return dlg(T,`<p>This is what changes in <b>${full(a)}</b>.</p>${SETS.filter(x=>s[x[0]]).map(([,key,o,v,,why])=>`<div class="card"><div class="pad"><b>${key}</b><div class="diff"><div class="r">− ${esc(o)}</div><div class="a">+ ${esc(v)}</div></div>${why?`<div class="t2">${why}</div>`:''}</div></div>`).join('')}`,
  `${btn('‹ Back',`paste:${id}:pick:${from}`)}<span class="grow"></span>${btn('Cancel','closedlg')}${btn(`Copy ${n===1?"it":"them"}`,'pasted:'+id,'on')}`)};
