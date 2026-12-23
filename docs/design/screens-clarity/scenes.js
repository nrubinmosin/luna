/* The page around the window, not part of the design: which scene, the window's size and the theme. */
const nc=(o={})=>()=>{A.newchat();Object.assign(U.nc,o)},ac=(id,f)=>()=>{U.panel='accounts';U.acc=id;U.open=!!id;if(f)f()},se=(s,f)=>()=>{if(f)f();A.sec(s)},en=(id,f,then)=>()=>{if(f)f();A.env(id);if(then)then()};
const noenv=()=>{DB.places=DB.places.slice(0,1);DB.acc=DB.acc.filter(a=>a.at==='pc')},lab=o=>{DB.places.push({id:'lab',n:'test-box',read:[],nets:[],vol:'luna-test-box-home',...o});DB.cxroots.lab={on:false,l:['~/projects']};DB.folders.lab=[];DB.share.lab={cc:null,cx:null}};
const none=()=>{DB.acc=[];DB.closed=[];DB.places=DB.places.slice(0,1);DB.folders.pc=[]};
const SCENES=[
 ['New chat',[
  ['new','Claude Code, all as set',nc()],
  ['new-picked','Some of it changed for this chat',nc({pick:{model:'Sonnet 5.6',mode:'plan'},wt:false,tools:true})],
  ['new-mode','Choosing its permissions',nc()],
  ['new-codex','Codex',nc({acc:'xm'})],
  ['new-codex-read','Codex, read-only sandbox',nc({acc:'xm',pick:{sandbox:'read-only',net:true}})],
  ['new-first','Nothing set up yet',()=>{none();A.newchat();Object.assign(U.nc,{acc:null,folder:null})}],
  ['new-one','One account, no folder yet',()=>{DB.acc=DB.acc.slice(0,1);DB.places=DB.places.slice(0,1);DB.folders.pc=[];A.newchat();U.nc.folder=null}],
  ['new-full','An account at its limit',()=>{acct('ch').lim[0]=L('5 hours',100,'today at 15:20');A.newchat();Object.assign(U.nc,{acc:'ch',folder:'notes'})}],
  ['new-out','An account not signed in',nc({acc:'cl',wt:false})],
  ['new-refused','An account the provider refuses',()=>{refuse();A.newchat();U.nc.acc='ch';U.nc.folder='notes'}],
  ['new-trust','A worktree in a folder not trusted yet',nc({folder:'site'})],
  ['new-gone','A folder that is gone',nc({folder:'site',gone:'site',wt:false})],
  ['new-unread','A settings file Luna cannot read',nc({unread:true})],
  ['new-error','The chat was not made',nc({err:'the disk is full.'})],
  ['new-env','In an environment',()=>{A.newchat();A.ncplace('dev');A.ncfolder('api')}],
  ['new-env-codex','Codex in an environment',()=>{A.newchat();A.ncplace('dev');A.ncfolder('api');U.nc.acc='dx'}],
  ['new-env-browse','Choosing a folder there',()=>{A.newchat();A.ncplace('dev');A.browse()}],
  ['new-env-off','A stopped environment',()=>{A.newchat();A.ncplace('ci')}],
  ['new-env-starting','It is starting',()=>{A.newchat();A.ncplace('ci');A.envstart('ci')}],
  ['new-env-failed','It did not start',()=>{A.newchat();A.ncplace('ci');set1('ci',{st:'err',err:'Its container keeps restarting.'})}]]],
 ['Accounts',[
  ['acc','Several accounts',ac('cw')],
  ['acc-list','The list (small window)',ac(null)],
  ['acc-empty','Nothing set up yet',()=>{none();U.panel='accounts'}],
  ['acc-one','One account',()=>{DB.acc=DB.acc.slice(0,1);DB.closed=[];DB.places=DB.places.slice(0,1);DB.share.pc.cc=null;ac('cw')()}],
  ['acc-many','Nine accounts',()=>{['blue','green','red','night'].forEach((n,i)=>DB.acc.splice(3+i,0,acc('m'+i,'cc',n,'pc',{plan:'Max',mail:n+'@example.com',lim:[L('5 hours',[5,48,83,20][i],'today at 18:00'),L('Week',[12,71,95,44][i],'Sunday at 08:00')]})));ac('m2')()}],
  ['acc-out','Not signed in',ac('cl')],
  ['acc-full','At its limit',ac('ch',()=>acct('ch').lim[0]=L('5 hours',100,'today at 15:20'))],
  ['acc-codex','Codex, close to its limit',ac('xm')],
  ['acc-refused','Refused by the provider',ac('ch',refuse)],
  ['acc-unread','Limits not known',ac('ch',()=>acct('ch').state='unread')],
  ['acc-env','In an environment, just signed in',ac('db',()=>acct('db').offer=true)],
  ['acc-root','The accounts folder is not there',ac('db',()=>{U.rootbad=true;DB.acc=DB.acc.filter(a=>a.at!=='pc')})],
  ['acc-share','Shared settings',ac('share:pc:cc')],
  ['acc-closed','A name without an account',ac('closed:claude/old')],
  ['acc-add','Add an account',ac('cw',()=>A.addacc('cc','pc'))],
  ['acc-signin','Sign in',ac('cl',()=>A.signin('cl'))],
  ['acc-signin-code','Sign in Codex in an environment',ac('dx',()=>A.signin('dx'))],
  ['acc-rename','Rename',ac('cw',()=>{A.rename('cw');U.dlg.r[1]='office'})],
  ['acc-delete','Delete',ac('cw',()=>A.dlg('delacc','cw'))],
  ['acc-edit','Edit settings',ac('cw',()=>A.edit('cw'))],
  ['acc-edit-copy','Edit settings that are a copy',ac('ch',()=>A.edit('ch'))],
  ['acc-edit-bad','Settings with a mistake',ac('cw',()=>A.edit('cw','bad'))],
  ['acc-edit-conflict','Settings changed on disk',ac('cw',()=>A.edit('cw','conflict'))],
  ['acc-edit-kept','Text kept from last time',ac('cw',()=>A.edit('cw','kept'))],
  ['acc-paste','Copy settings: what',ac('db',()=>A.paste('db','pick','cw'))],
  ['acc-paste-look','Copy settings: review',ac('db',()=>A.paste('db','look','cw'))]]],
 ['Settings',[
  ['set','Window',se('window')],['set-list','The list (small window)',()=>{U.panel='settings'}],['set-chats','New chats',se('chats')],['set-helpers','Helpers',se('helpers')],
  ['set-trust','Trusted folders',se('trust')],['set-pc','This PC',se('pc')],
  ['set-updates','Updates, nothing to do',se('updates')],
  ['set-updates-new','A new Luna, and a CLI that failed',se('updates',()=>{DB.luna.new='0.32.0';DB.bad={c:'cc',v:'2.1.291',to:'2.1.290'};DB.cli.pc.cc.away='2.1.291';DB.cli.pc.cc.back=null;DB.cli.dev.cx.get='0.173.0'})],
  ['set-updates-core','Sessions still on the old Luna',se('updates',()=>DB.luna.old='0.30.2')],
  ['set-updates-env','Updates, with environments not up',se('updates',()=>place('dev').st='link')],
  ['set-trust-env','Trusted folders, with environments not up',se('trust',()=>place('dev').st='nodock')]]],
 ['Environments',[
  ['env-none','None yet',()=>{noenv();U.panel='envs'}],
  ['env-none-docker','None yet, and no Docker',()=>{noenv();DB.docker=false;U.panel='envs'}],
  ['env','Running',en('dev')],
  ['env-list','The list (small window)',()=>{place('dev').upd=1;U.panel='envs'}],
  ['env-menu','Its line in Menu',()=>{U.menu='main'}],
  ['env-off','Stopped',en('ci')],
  ['env-start','Starting',en('ci',()=>A.envstart('ci'))],
  ['env-new','New environment',()=>{en('dev')();A.newenv();U.newenv='test-box'}],
  ['env-making','Being made: the download',en('lab',()=>lab({st:'load',step:1}))],
  ['env-making-2','Being made: the last steps',en('lab',()=>lab({st:'load',step:3}))],
  ['env-ready','Just made',en('lab',()=>lab({st:'on'}))],
  ['env-part','Making it broke off',en('lab',()=>lab({st:'part',err:'The disk is full. The image is downloaded already.'}))],
  ['env-err','It did not start',en('ci',()=>set1('ci',{st:'err',err:'Its container keeps restarting.'}))],
  ['env-update','An update is ready',en('dev',()=>place('dev').upd=1)],
  ['env-old','It needs an update to connect',en('dev',()=>place('dev').st='old')],
  ['env-updating','Being updated',en('dev',()=>place('dev').st='upd')],
  ['env-update-no','The update did not work',en('dev',()=>set1('dev',{upd:1,err:'The update did not work, and it runs as before: the download took too long.'}))],
  ['env-fix','An update broke off',en('dev',()=>place('dev').st='fix')],
  ['env-link','No contact with it',en('dev',()=>set1('dev',{st:'link',err:"Luna's core in it stopped twice in a row."}))],
  ['env-behind','Settings on their way',en('dev',()=>place('dev').behind='2 Library items wait until its chats are idle.')],
  ['env-docker','Docker is not running',en('dev',()=>{DB.docker=false;envs().forEach(p=>{p.was=p.st;p.st='nodock'})})],
  ['env-check','Updates could not be looked for',en('dev',()=>DB.envchk='The image registry did not answer.')],
  ['env-unread','The list cannot be read',en('dev',()=>DB.envbad='Its file environments.json is damaged: a comma is missing in line 12.')],
  ['env-stop','Stop one',en('dev',()=>0,()=>A.dlg('envstop','dev'))],
  ['env-updask','Update one',en('dev',()=>place('dev').upd=1,()=>A.dlg('envupd','dev'))],
  ['env-remove','Remove one',en('ci',()=>0,()=>A.dlg('envdel','ci'))],
  ['env-gone','A removal broke off',en('ci',()=>set1('ci',{st:'gone',forget:1,err:'Docker did not delete the volume: it is in use.'}))],
  ['env-forget','Forget one',en('ci',()=>set1('ci',{st:'gone',forget:1,err:'Docker did not delete the volume: it is in use.'}),()=>A.dlg('envforget','ci'))],
  ['env-new-chat','From New chat',()=>{A.newchat();place('dev').st='old';A.ncplace('dev')}],
  ['env-accounts','From Accounts',ac('cw',()=>place('dev').st='link')],
  ['env-library','From the Library',()=>{place('dev').st='link';U.panel='library'}]]]];
function refuse(){Object.assign(acct('ch'),{state:'no',why:'the organization is turned off (seen today at 11:02).'})}
function scene(id){DB=fresh();U=blank();const s=SCENES.flatMap(g=>g[1]).find(x=>x[0]===id)||SCENES[0][1][0];s[2]();if(s[0]==='new-mode')U.menu='ncmode';render()}
function theme(t){document.documentElement.dataset.theme=t;try{localStorage.setItem('luna-mock-theme',t)}catch(e){}$('#th').textContent='Theme: '+t}
(function(){
 const opt=(v,t)=>`<option value="${v}">${t}</option>`;
 document.body.insertAdjacentHTML('afterbegin',`<header class="mk"><b>New chat, Accounts, Settings, Environments</b><label>Show <select class="in" id="sc">${SCENES.map(([g,l])=>`<optgroup label="${g}">${l.map(x=>opt(x[0],x[1])).join('')}</optgroup>`).join('')}</select></label><label>Window <select class="in" id="sz">${opt('','1000 × 620')+opt('small','683 × 400')+opt('large','1360 × 820')}</select></label><span class="grow"></span><button class="btn" id="th">Theme</button></header><div class="stage"><div class="win"></div></div>`);
 const h=()=>new URLSearchParams(location.hash.slice(1)),put=(k,v)=>{const p=h();if(v)p.set(k,v);else p.delete(k);location.hash=p};
 $('#sc').onchange=e=>put('s',e.target.value);$('#sz').onchange=e=>put('size',e.target.value);
 $('#th').onclick=()=>theme(document.documentElement.dataset.theme==='dark'?'light':'dark');
 const go=()=>{const p=h();$('#sc').value=p.get('s')||'new';$('#sz').value=p.get('size')||'';$('.win').dataset.size=$('#sz').value;scene($('#sc').value)};
 let t='dark';try{t=localStorage.getItem('luna-mock-theme')||t}catch(e){}theme(h().get('theme')||t);window.addEventListener('hashchange',go);go()})();
