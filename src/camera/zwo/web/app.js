'use strict';
const $=id=>document.getElementById(id);
let words=Object.create(null), lang='en';
const t=key=>words[lang]?.[key]??words.en?.[key]??key;
// The theme is a browser-local preference, shared by login and studio.
const themeButton=$('theme-toggle');
let theme='dark';
try{if(localStorage.getItem('zwo-theme')==='light')theme='light';}catch{}
function renderTheme(){
 const light=theme==='light';
 document.documentElement.dataset.theme=theme;
 const key=light?'themeDark':'themeLight';
 const label=words[lang]?.[key]??words.en?.[key]??(light?'Switch to dark theme':'Switch to light theme');
 themeButton.setAttribute('aria-label',label);themeButton.title=label;
 themeButton.querySelector('.theme-sun').toggleAttribute('hidden',light);
 themeButton.querySelector('.theme-moon').toggleAttribute('hidden',!light);
}
themeButton.onclick=()=>{
 theme=theme==='light'?'dark':'light';
 try{localStorage.setItem('zwo-theme',theme);}catch{}
 renderTheme();
};
renderTheme();
const labelName=name=>words[lang]?.names?.[name]??words.en?.names?.[name]??name;
const encoderLabel=name=>words[lang]?.encoderNames?.[name]??words.en?.encoderNames?.[name]??name;
function interpolate(key, values){return t(key).replace(/\{([a-zA-Z]+)\}/g,(match,name)=>Object.hasOwn(values,name)?String(values[name]):match);}
function selectLanguage(requested){
 for(const candidate of [requested,requested?.split('-')[0]]){
  if(candidate&&Object.hasOwn(words,candidate.toLowerCase()))return candidate.toLowerCase();
 }
 return null;
}
async function loadLocales(){
 words=await api('/assets/locales.json');
 let saved;try{saved=localStorage.getItem('zwo-language');}catch{}
 lang=selectLanguage(saved)??(navigator.languages??[navigator.language]).map(selectLanguage).find(Boolean)??'en';
 const select=$('language');
 select.replaceChildren(...Object.keys(words).sort().map(code=>new Option(words[code].languageName,code)));
 select.disabled=false;
}
const primary=new Set(['Gain','Exposure','WB_R','WB_B','Temperature','AutoExpMaxGain','AutoExpMaxExpMS','AutoExpTargetBrightness']);
const rows=new Map();let busy=false, connection='connecting', message={key:'reading',extra:'',error:false,raw:false}, lastData=[];
const presets=[['50 Hz · 10 ms',10000],['50 Hz · 20 ms',20000],['50 Hz · 40 ms',40000],['50 Hz · 50 ms',50000],['60 Hz · 8.33 ms',8333],['60 Hz · 16.67 ms',16667],['60 Hz · 25 ms',25000],['60 Hz · 33.33 ms',33333]];
function preview(){const p=$('protocol').value;const url=document.body.dataset.mediaScheme+'://'+location.hostname+':'+(p==='hls'?document.body.dataset.hlsPort:document.body.dataset.webrtcPort)+'/zwo/';$('rtsp').href='rtsp://'+location.hostname+':'+document.body.dataset.rtspPort+'/zwo';$('preview').src=url;$('external').href=url;}
$('protocol').onchange=preview;
function showStatus(){ $('status').textContent=(message.raw?message.key:t(message.key))+(message.extra?' '+message.extra:'');$('status').classList.toggle('error',message.error); }
function status(key,error=false,extra='',raw=false){message={key,error,extra,raw};showStatus();}
function showConnection(){ $('connection').textContent=t(connection); }
function display(c){if(c.current===null)return t('unavailable');if(c.name==='Temperature')return (c.current/10).toLocaleString(lang,{minimumFractionDigits:1,maximumFractionDigits:1})+' °C';if(c.name==='Exposure')return c.current+' µs ('+(c.current/1000).toLocaleString(lang,{maximumFractionDigits:3})+' ms)';return String(c.current);}
function element(tag,text,cls){const node=document.createElement(tag);if(text!==undefined)node.textContent=text;if(cls)node.className=cls;return node;}
function syncPreset(row){if(!row.preset)return;const value=row.input.valueAsNumber;row.preset.value=!row.auto.checked&&presets.some(p=>p[1]===value)?String(value):'';}
function sync(row,c){row.name.textContent=labelName(c.name);row.name.title=c.name;row.value.textContent=display(c)+(c.auto?' · '+t('auto'):'');row.desc.textContent=c.description+' | '+t('range')+' '+c.min+' – '+c.max+' · '+t('default')+' '+c.default;if(row.input){row.apply.textContent=t('apply');row.autoText.textContent=' '+t('auto');row.input.setAttribute('aria-label',labelName(c.name));if(!row.dirty&&document.activeElement!==row.input){row.input.value=c.current??'';row.auto.checked=!!c.auto;row.input.disabled=row.auto.checked;}if(row.preset){row.preset.options[0].textContent=t('off');row.presetLabel.textContent=t('flicker');row.hint.textContent=t('hint');syncPreset(row);}}else{row.readonly.textContent=t(c.writable?'noteditable':'readonly');}}
function create(c){
 const root=element('div',undefined,'control'),head=element('div',undefined,'control-head'),name=element('strong',c.name),value=element('span','','value'),desc=element('div','','muted');head.append(name,value);root.append(head,desc);const row={root,name,value,desc,dirty:false,input:null,auto:null};
 if(c.live_writable){
  const edit=element('div',undefined,'edit'),input=element('input');input.type='number';input.step='1';input.min=String(c.min);input.max=String(c.name==='Exposure'?Math.min(c.max,1000000):c.name==='AutoExpMaxExpMS'?Math.min(c.max,1000):c.max);const auto=element('input');auto.type='checkbox';auto.disabled=!c.auto_supported;const label=element('label',undefined,'auto'),autoText=document.createTextNode('');label.append(auto,autoText);const apply=element('button');Object.assign(row,{input,auto,autoText,apply});
  input.oninput=()=>{row.dirty=true;syncPreset(row);};auto.onchange=()=>{row.dirty=true;input.disabled=auto.checked;syncPreset(row);};
  apply.onclick=async()=>{if(busy)return;const value=input.valueAsNumber;if(!auto.checked&&(!input.checkValidity()||!Number.isSafeInteger(value))){status('invalid',true);return;}busy=true;apply.disabled=true;try{const data=await api('/api/control',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({name:c.name,value:auto.checked?null:value,auto:auto.checked})});row.dirty=false;render(data);status('changed',false,labelName(c.name));}catch(e){row.dirty=false;status(e.message,true,'',true);}finally{apply.disabled=false;busy=false;}};
  edit.append(input,label,apply);root.append(edit);
  if(c.name==='Exposure'){
   const presetLabel=element('label','','muted'),preset=element('select'),hint=element('p','','muted');preset.id='exposure-preset';presetLabel.htmlFor=preset.id;preset.className='exposure-preset';const custom=element('option');custom.value='';preset.append(custom);
   for(const [text,us] of presets){if(us<c.min||us>Number(input.max))continue;const option=element('option',text);option.value=String(us);preset.append(option);}
   preset.onchange=()=>{if(!preset.value)return;row.dirty=true;auto.checked=false;input.disabled=false;input.value=preset.value;};
   Object.assign(row,{preset,presetLabel,hint});root.append(presetLabel,preset,hint);
  }
 }else{row.readonly=element('div','','muted');root.append(row.readonly);}
 rows.set(c.name,row);$(primary.has(c.name)?'primary':'other').append(root);return row;
}
function render(data){lastData=data;for(const c of data){let row=rows.get(c.name);if(!row)row=create(c);sync(row,c);}}
function localize(){renderTheme();document.documentElement.lang=lang;$('language').value=lang;$('language').setAttribute('aria-label',t('languageSelector'));for(const el of document.querySelectorAll('[data-t]'))el.textContent=t(el.dataset.t);$('protocol').setAttribute('aria-label',t('protocol'));$('preview').title=t('video');showStatus();showConnection();render(lastData);renderVideo();renderSecurity();}
$('language').onchange=()=>{lang=selectLanguage($('language').value)??'en';try{localStorage.setItem('zwo-language',lang);}catch{}localize();};
function returnToLogin(){securityChanged=true;$('preview').src='about:blank';location.replace('/');}
async function api(url,options){
 if(securityChanged)throw Error(t('loginRequired'));
 const headers=new Headers(options?.headers);headers.set('X-ZWO-Request','1');
 const response=await fetch(url,{cache:'no-store',...options,headers,credentials:'same-origin'});
 if(response.status===401){returnToLogin();throw Error(t('loginRequired'));}
 if(!response.ok){let detail;try{detail=(await response.json()).error;}catch{}throw Error(detail||'HTTP '+response.status);}
 return response.json();
}
async function refresh(){if(busy||securityBusy||securityChanged||videoData?.restarting)return;busy=true;try{render(await api('/api/controls'));connection='connected';showConnection();if(!message.error&&message.key!=='saved'&&message.key!=='changed')status('updated');}catch(e){connection='disconnected';showConnection();status(e.message,true,'',true);}finally{busy=false;}}
$('save').onclick=async()=>{if(busy)return;busy=true;$('save').disabled=true;try{render(await api('/api/settings/save',{method:'POST',headers:{'Content-Type':'application/json'},body:'null'}));status('saved');}catch(e){status(e.message,true,'',true);}finally{$('save').disabled=false;busy=false;}};
let videoData=null, videoInitialized=false, videoBusy=false, videoMessage='', videoError=false, videoMessageRaw=false, videoEpoch=0, videoPolling=false;
const videoFields={width:'video-width',height:'video-height',fps:'video-fps',bitrate_kbps:'video-bitrate',encoder:'video-encoder'};
function sameVideo(a,b){return Object.keys(videoFields).every(k=>a[k]===b[k]);}
function videoSummary(c){return c.width+' × '+c.height+' · '+c.fps+' FPS · '+c.bitrate_kbps+' kbit/s · '+c.encoder;}
function readVideoForm(){const config={};for(const [key,id] of Object.entries(videoFields))config[key]=key==='encoder'?$(id).value:$(id).valueAsNumber;return config;}
function validVideoForm(config){return !!videoData?.encoders?.includes(config.encoder)&&Object.entries(config).every(([k,v])=>k==='encoder'||Number.isSafeInteger(v));}

function fullDimensions(w,h){
 if(!Number.isSafeInteger(w)||!Number.isSafeInteger(h)||w<8||h<2)return null;
 return {width:Math.floor(Math.min(w,16384)/8)*8,height:Math.floor(Math.min(h,16384)/2)*2};
}
$('video-full').onclick=()=>{
 if(videoBusy||!videoData)return;
 const full=fullDimensions(videoData.max_width,videoData.max_height);if(!full)return;
 videoMessage='';videoError=false;
 $('video-width').value=String(full.width);$('video-height').value=String(full.height);renderVideo();
};
function renderVideo(){
 if(!videoData)return;
 const {active,saved,max_width,max_height,frames,measured_fps,encoders,fallback_from,restarting,restart_error}=videoData;
 const select=$('video-encoder');
 const names=encoders??[];
 if(Array.from(select.options,o=>o.value).join('|')!==names.join('|')){
   const previous=select.value;
   select.replaceChildren(...names.map(name=>new Option(encoderLabel(name),name)));
   if(names.includes(previous))select.value=previous;
 }
 for(const option of select.options)option.textContent=encoderLabel(option.value);
 $('encoder-warning').textContent=fallback_from?interpolate('fallbackEncoder',{active:active.encoder,requested:fallback_from}):'';
 $('video-active').textContent=t('activeVideo')+' '+videoSummary(active);
 $('video-saved').textContent=saved?t('savedVideo')+' '+videoSummary(saved):t('noSavedVideo');
 const hasLimits=Number.isSafeInteger(max_width)&&Number.isSafeInteger(max_height)&&max_width>0&&max_height>0;
 $('sensor-resolution').textContent=hasLimits?max_width+' × '+max_height+' px · '+(max_width*max_height/1000000).toLocaleString(lang,{maximumFractionDigits:2})+' MP':t('unavailable');
 const full=fullDimensions(max_width,max_height);
 $('video-full').disabled=videoBusy||restarting||!full;
 $('video-stats').textContent=t('actualFps')+' : '+(measured_fps===null?'…':measured_fps.toLocaleString(lang,{maximumFractionDigits:2}))+' | '+t('sentFrames')+' : '+frames.toLocaleString(lang);
 if(full){$('video-width').max=String(full.width);$('video-height').max=String(full.height);}
 if(!videoInitialized&&hasLimits&&names.includes(active.encoder)){
   for(const [key,id] of Object.entries(videoFields))$(id).value=active[key];
   videoInitialized=true;
 }
 const disabled=videoBusy||restarting||!hasLimits||!videoInitialized||!names.includes(select.value);
 $('video-save').disabled=disabled;
 $('video-restart').disabled=disabled;
 for(const id of Object.values(videoFields))$(id).disabled=videoBusy||!!restarting;
 $('video-status').textContent=restarting?t('restartingVideo'):restart_error?restart_error:videoMessage?(videoMessageRaw?videoMessage:t(videoMessage)):(saved&&!sameVideo(saved,active)?t('pendingVideo'):t('videoReady'));
 $('video-status').classList.toggle('error',videoError||!!restart_error);
}
$('video-form').oninput=()=>{videoMessage='';videoError=false;renderVideo();};
async function refreshVideo(){
 if(videoBusy||videoPolling||securityBusy||securityChanged)return;
 const epoch=videoEpoch;videoPolling=true;
 try{
   const next=await api('/api/video');
   if(videoBusy||epoch!==videoEpoch)return;
   const old=videoData;videoData=next;
   if(old&&next.generation!==old.generation){
     preview();
     if(old.restarting&&!next.restarting&&!next.restart_error){videoMessage='videoApplied';videoMessageRaw=false;videoError=false;}
     refresh();
   }
   renderVideo();
 }catch(e){if(!videoData&&!videoBusy&&epoch===videoEpoch){$('video-status').textContent=e.message;$('video-save').disabled=true;$('video-restart').disabled=true;}}
 finally{videoPolling=false;}
}
async function sendVideoConfig(url,save){
 if(videoBusy||!videoData||videoData.restarting)return;
 if(!$('video-form').reportValidity())return;
 const config=readVideoForm();if(!validVideoForm(config))return;
 videoEpoch++;videoBusy=true;videoMessage='';videoError=false;renderVideo();
 try{
   videoData=await api(url,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(config)});
   if(save){videoMessage='videoSaved';videoMessageRaw=false;}
 }catch(e){videoError=true;videoMessage=e.message;videoMessageRaw=true;}
 finally{videoBusy=false;renderVideo();}
}
$('video-form').onsubmit=event=>{event.preventDefault();return sendVideoConfig('/api/video',true);};
$('video-restart').onclick=()=>sendVideoConfig('/api/video/restart',false);
$('refresh').onclick=()=>{status('refreshing');refresh();refreshVideo();};
let securityBusy=false,securityChanged=false,securityMessage='',securityError=false;
const securityEnabled=document.body.dataset.authEnabled==='true';
const passwordToggles=[...document.querySelectorAll('.password-toggle')];
function renderPasswordToggles(){
 for(const button of passwordToggles){
  const visible=$(button.getAttribute('aria-controls')).type==='text';
  const label=t(visible?'passwordHide':'passwordShow')+' : '+t(button.dataset.passwordLabel);
  button.setAttribute('aria-label',label);button.title=label;
  button.querySelector('.eye-open').toggleAttribute('hidden',visible);
  button.querySelector('.eye-closed').toggleAttribute('hidden',!visible);
  button.classList.toggle('password-visible',visible);
  button.hidden=false;
 }
}
function maskPasswords(){
 for(const button of passwordToggles)$(button.getAttribute('aria-controls')).type='password';
 renderPasswordToggles();
}
for(const button of passwordToggles)button.onclick=()=>{
 const input=$(button.getAttribute('aria-controls'));
 input.type=input.type==='password'?'text':'password';
 renderPasswordToggles();
};
function renderSecurity(){
 renderPasswordToggles();
 $('logout').hidden=!securityEnabled;
 $('logout').disabled=securityBusy||securityChanged;
 $('security-form').hidden=!securityEnabled||securityChanged;
 $('security-disabled').hidden=securityEnabled;
 $('security-submit').disabled=securityBusy||securityChanged;
 $('security-reconnect').hidden=!securityChanged;
 $('security-status').textContent=securityMessage?t(securityMessage):'';
 $('security-status').classList.toggle('error',securityError);
}
$('security-reconnect').onclick=()=>location.reload();
$('logout').onclick=async()=>{
 if(securityBusy||securityChanged)return;
 securityBusy=true;renderSecurity();
 try{await api('/api/security/logout',{method:'POST'});returnToLogin();}
 catch(error){if(!securityChanged){securityMessage='logoutFailed';securityError=true;status('logoutFailed',true);}}
 finally{securityBusy=false;renderSecurity();}
};
$('security-form').onsubmit=async event=>{
 event.preventDefault();if(!securityEnabled||securityBusy||securityChanged)return;
 const current=$('security-current').value,newPassword=$('security-new').value,confirmation=$('security-confirm').value;
 maskPasswords();
 securityError=true;
 if(!/^[!-~]{8,128}$/.test(newPassword)){securityMessage='securityInvalidPassword';renderSecurity();return;}
 if(newPassword!==confirmation){securityMessage='securityMismatch';renderSecurity();return;}
 if(current===newPassword){securityMessage='securitySamePassword';renderSecurity();return;}
 securityBusy=true;securityMessage='securitySaving';securityError=false;renderSecurity();
 try{
   await api('/api/security/password',{method:'POST',headers:{'Content-Type':'application/json','X-ZWO-Password-Change':'1'},body:JSON.stringify({current,new:newPassword,confirmation})});
   $('security-form').reset();returnToLogin();
 }catch(error){securityError=true;securityMessage=Object.hasOwn(words.en??{},error.message)?error.message:'securitySaveFailed';}
 finally{securityBusy=false;renderSecurity();}
};
async function start(){
 try{await loadLocales();localize();preview();refresh();refreshVideo();setInterval(refresh,3000);setInterval(refreshVideo,3000);}
 catch(error){$('connection').textContent='Unable to load interface: '+error.message;}
}
window.addEventListener('pageshow',event=>{if(event.persisted)location.reload();});
start();
