'use strict';
const $=id=>document.getElementById(id);
let words=Object.create(null), lang='en', message='', busy=false;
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
function selectLanguage(value){
 for(const code of [value,value?.split('-')[0]]){
  if(code&&Object.hasOwn(words,code.toLowerCase()))return code.toLowerCase();
 }
 return null;
}
function render(){
 renderTheme();
 document.documentElement.lang=lang;
 $('language').value=lang;
 $('language').setAttribute('aria-label',t('languageSelector'));
 for(const el of document.querySelectorAll('[data-t]'))el.textContent=t(el.dataset.t);
 $('login-status').textContent=message?t(message):'';
 $('login-status').classList.toggle('error',!!message&&!busy);
 $('login-submit').disabled=busy;
}
$('language').onchange=()=>{
 lang=selectLanguage($('language').value)??'en';
 try{localStorage.setItem('zwo-language',lang);}catch{}
 render();
};
$('login-form').onsubmit=async event=>{
 event.preventDefault();
 if(busy||$('login-submit').disabled)return;
 busy=true;message='loginWorking';render();
 try{
  const response=await fetch('/api/security/login',{
   method:'POST',cache:'no-store',credentials:'same-origin',
   headers:{'Content-Type':'application/json','X-ZWO-Request':'1'},
   body:JSON.stringify({username:$('login-username').value,password:$('login-password').value})
  });
  if(response.ok){
   $('login-password').value='';
   const check=await fetch('/',{cache:'no-store',credentials:'same-origin'});
   if(check.ok){location.replace('/');return;}
   message=check.status===401?'loginSessionBlocked':'loginUnavailable';
  }else
  message=response.status===401?'loginInvalid':response.status===429?'loginRetry':'loginUnavailable';
 }catch{message='loginUnavailable';}
 $('login-password').value='';busy=false;render();$('login-password').focus();
};
async function start(){
 try{
  const response=await fetch('/assets/locales.json',{cache:'no-store'});
  if(!response.ok)throw Error('Translations unavailable');
  words=await response.json();
  let saved;try{saved=localStorage.getItem('zwo-language');}catch{}
  lang=selectLanguage(saved)??(navigator.languages??[navigator.language]).map(selectLanguage).find(Boolean)??'en';
  $('language').replaceChildren(...Object.keys(words).sort().map(code=>new Option(words[code].languageName,code)));
  $('language').disabled=false;$('login-http').hidden=location.protocol==='https:';render();$('login-password').focus();
 }catch{$('login-status').textContent='Unable to load the sign-in page. Reload to retry.';}
}
window.addEventListener('pageshow',event=>{if(event.persisted)location.reload();});
start();
