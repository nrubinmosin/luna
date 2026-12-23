/* Example data. Nothing here is a person's own: the names, numbers and versions are made up. */
const CLI={cc:{n:'Claude Code',c:'cc',dir:'anthropic',p:'claude',file:'settings.json',who:'Anthropic'},cx:{n:'Codex',c:'cx',dir:'openai',p:'codex',file:'config.toml',who:'OpenAI'}};
const L=(k,pct,when)=>({k,pct,when});
const acc=(id,cli,name,at,o)=>({id,cli,name,at,state:'in',plan:'',mail:'',lim:[],read:'14:05',helpers:true,trust:[],hooks:[],chats:[],set:{},...o});
const fresh=()=>({
 now:'14:05',
 places:[
  {id:'pc',n:'This PC',st:'on'},
  {id:'dev',n:'dev-box',st:'on',upd:null,read:['E:\\Datasets'],nets:['shop_default'],vol:'luna-dev-box-home'},
  {id:'ci',n:'ci-box',st:'off',upd:null,read:[],nets:[],vol:'luna-ci-box-home'}],
 acc:[
  acc('cw','cc','work','pc',{plan:'Max',mail:'work@example.com',lim:[L('5 hours',34,'today at 15:20'),L('Week',52,'Saturday at 09:00'),L('Week, Fable',21,'Saturday at 09:00')],
   trust:['E:\\Projects\\luna','E:\\Projects\\shop'],hooks:[['When a turn ends, runs notify.ps1','script'],['Before a command, runs check_command.py','']],chats:['Checkout tests','Fix the parser'],
   set:{model:'Opus 5.6',effort:'high',mode:'default'}}),
  acc('ch','cc','home','pc',{plan:'Pro',mail:'home@example.com',lim:[L('5 hours',61,'today at 17:40'),L('Week',38,'Monday at 12:00')],trust:['E:\\Projects\\notes'],
   hooks:[['When a turn ends, runs notify.ps1','']],set:{}}),
  acc('cl','cc','lab','pc',{state:'out'}),
  acc('xm','cx','main','pc',{plan:'Plus',mail:'main@example.com',lim:[L('5 hours',12,'today at 18:30'),L('Week',76,'Friday at 18:00')],
   hooks:[['When a turn ends, runs codex_done.py','review']],set:{model:'gpt-6',sandbox:'workspace-write',approval:'on-request'}}),
  acc('db','cc','box','dev',{plan:'Pro',mail:'box@example.com',lim:[L('5 hours',8,'today at 19:10'),L('Week',15,'Tuesday at 08:00')],trust:['~/projects/api'],set:{}}),
  acc('dx','cx','build','dev',{plan:'Plus',mail:'build@example.com',lim:[L('5 hours',22,'today at 18:05'),L('Week',31,'Sunday at 10:00')],set:{model:'gpt-6'}})],
 // on: the account the others copy; auto: one choice for both CLIs
 share:{pc:{cc:'cw',cx:null},dev:{cc:null,cx:null}},auto:true,shared:{pc:'Copied to 2 accounts today at 13:12.'},
 closed:['claude/old'],
 root:'E:\\Luna\\accounts',lib:'E:\\Luna\\library',
 folders:{pc:[['luna','E:\\Projects',1,3],['notes','E:\\Projects',0,1],['shop','E:\\Projects',1,2],['site','E:\\Projects',1,0]],dev:[['api','~/projects',1,1],['shop','~/projects',1,0]]},
 pref:{scale:100,editor:'code --wait',sound:true,gsync:'on',wt:true,tools:false,copy:'account',max:32,compact:0,awake:true},
 keep:{},
 cxroots:{pc:{on:true,l:['E:\\Projects']},dev:{on:false,l:['~/projects']},ci:null},
 luna:{v:'0.31.0',new:null,core:'today at 09:12',old:null,at:'13:40'},
 cli:{pc:{cc:{v:'2.1.290',at:'13:40',back:'2.1.288',also:['2.1.288']},cx:{v:'0.172.0',at:'13:40',back:'0.171.0',also:['0.171.0']}},
  dev:{cc:{v:'2.1.288',at:'13:52',back:'2.1.286',also:['2.1.286']},cx:{v:'0.172.0',at:'13:52',back:null,also:[]}},ci:null},
 bad:null,
 docker:true,envbad:null,envchk:null, // Docker Desktop runs; the list cannot be read; no look for updates, and why
});

/* What each value of a setting means. The first word is the CLI's own and is what Luna passes (ADR-0048). */
const MODELS={cc:[['Opus 5.6'],['Sonnet 5.6'],['Haiku 5.5'],['Fable 5.2'],['Opus 5.5','old'],['Sonnet 5.5','old']],cx:[['gpt-6'],['gpt-6-mini'],['gpt-5.5','old']]};
const EFFORT={cc:['low','medium','high','xhigh','max','ultracode'],cx:['low','medium','high','xhigh','max','ultra']};
const MODE=[['default','asks before edits and commands'],['acceptEdits','edits files, asks before commands'],['plan','reads and plans, changes nothing'],['auto','Claude Code reviews risky actions itself'],['dontAsk','never asks: what is not allowed already is refused'],['bypassPermissions','no permission checks']];
const SANDBOX=[['read-only','commands only read the disk'],['workspace-write','commands write inside the folder and temp'],['danger-full-access','no sandbox at all']];
const APPROVAL=[['on-request','asks before anything the sandbox would block'],['never','never asks: what the sandbox blocks fails']];
const REVIEWER=[['user','you answer what Codex asks'],['auto_review','a reviewer model answers, and the turn goes on']];
