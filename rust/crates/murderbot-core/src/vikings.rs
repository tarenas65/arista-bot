//! Viking assistance is opt-in. No chat text or generic Send/OK button is used.
use crate::{collectives::{self,BossSource,CollectiveConfig}, engine::BotEngine, i18n::{self,OcrToken}, models::{AccountConfig,BossListKind}};
use murderbot_adb::AdbClient;
use serde::{Deserialize,Serialize};
use std::collections::HashMap;
use tokio::time::{sleep,Duration};

#[derive(Default,Debug,Clone,Copy,Serialize,Deserialize,PartialEq,Eq)]
pub struct Destinations {
    pub colectivo: bool,
    pub alianza: bool,
}
impl Destinations {
    pub fn for_account(a:&AccountConfig)->Self{
        let mut d=a.tareas.boss_hunt.avisos_vikingos;
        d.colectivo &= a.collective_id.as_deref().is_some_and(|s|!s.trim().is_empty());
        d
    }
    pub fn label(self)->&'static str {
        match (self.colectivo,self.alianza) {
            (true,true)=>"Colectivo y Alianza",
            (true,false)=>"Colectivo",
            (false,true)=>"Alianza",
            _=>"Sin publicar",
        }
    }
}

#[derive(Default,Debug)]
pub(crate) struct Notices(HashMap<(String,i32,i32,bool),i64>);
impl Notices {
    fn reserve(&mut self,scope:&str,x:i32,y:i32,alliance:bool,now:i64,ttl:i64)->bool{
        self.0.retain(|_,until|*until>now);
        let key=(scope.to_owned(),x,y,alliance);
        if self.0.contains_key(&key){return false}
        self.0.insert(key,now+ttl.clamp(30,1800));
        true
    }
}
fn button(ts:&[OcrToken],labels:&[&str])->Option<(i32,i32)>{
    let mut candidates=ts.iter().filter(|t|t.conf>=0.82 && labels.contains(&i18n::normalize(&t.text).as_str()));
    let b=candidates.next()?;
    candidates.next().is_none().then_some((b.x,b.y))
}
fn alliance_control(ts:&[OcrToken])->Option<(i32,i32)> {
    let low=i18n::join_tokens(ts);
    if i18n::has_any(&low,"disconnect") || i18n::is_insufficient_gems_or_store(&low) || collectives::is_player_or_city_card(ts){return None}
    button(ts,&[
        "ask alliance for help",
        "request alliance help",
        "pedir ayuda a la alianza",
        "pedir ayuda de la alianza",
        "solicitar ayuda de la alianza",
        "solicitar ayuda a la alianza",
    ])
}

impl BotEngine {
    async fn viking_live(&self,acc:&AccountConfig)->bool{
        let st=self.state.read().await;
        !st.config.dry_run && st.accounts.get(&acc.id).is_some_and(|a|
            a.corriendo && !a.capabilities.desactivada && a.device==acc.device &&
            a.collective_id==acc.collective_id && a.server_id==acc.server_id &&
            Destinations::for_account(a)==Destinations::for_account(acc) &&
            (a.collective_id.as_deref().unwrap_or("").trim().is_empty() ||
             collectives::validate_membership(a,&st.collectives).is_ok()))
    }

    /// The caller holds this account's device lock. Never use the map center for an alert.
    pub(crate) async fn viking_help(&self,a:&AccountConfig,col:&CollectiveConfig,cli:&AdbClient,
        point:(i32,i32),tier:u8, difficulty:Option<&str>)->bool {
        let d=Destinations::for_account(a);
        if d==Destinations::default() || !self.viking_live(a).await{return false}
        if cli.tap(point.0,point.1).await.is_err(){return false}
        sleep(Duration::from_millis(850)).await;
        let Ok((frame,ts))=self.fast_ocr(cli,None).await else{return false};
        let card:Vec<_>=ts.iter().filter(|t|t.conf>=0.65 && t.y>frame.height as i32/10 && t.y<frame.height as i32*9/10).cloned().collect();
        let text=i18n::join_tokens(&card);
        let coords=i18n::parse_map_coords(&card);
        if collectives::is_player_or_city_card(&card) || collectives::sanitize_pve_boss(&text)!=Some("viking")
            || collectives::explicit_tier(&text)!=Some(tier) || coords.is_none() || coords==Some((0,0))
            || i18n::has_any(&text,"disconnect") || i18n::is_insufficient_gems_or_store(&text)
            || !self.viking_live(a).await {
            self.log(&a.nombre,"Vikingo sin tarjeta, nivel o coordenadas verificables. Aviso omitido.").await;
            return false
        }
        let (x,y)=coords.unwrap();
        let diff=collectives::parse_viking_difficulty(&text).or(difficulty);
        let now=chrono::Local::now().timestamp();
        let ttl=col.filtros.ttl_segundos;
        let (queued,alliance)={
            let mut st=self.state.write().await;
            let Some(cur)=st.accounts.get(&a.id) else{return false};
            if st.config.dry_run || !cur.corriendo || Destinations::for_account(cur)!=d ||
               collectives::check_instance_boss_allowed_for_list(cur,col,&st.config.catalogo_jefes,BossListKind::Autosetter,"viking",tier,diff).is_err(){return false}
            let queued=if d.colectivo && collectives::validate_membership(cur,&st.collectives).is_ok_and(|c|c.id==col.id) &&
                st.viking_notices.reserve(&col.id,x,y,false,now,ttl){
                Some(st.queues.enqueue_with_difficulty(col,&a.server_id,"viking",tier,diff,x,y,BossSource::VisualScout,&a.nombre,None,now))
            } else {None};
            let scope=if a.server_id.trim().is_empty(){&a.id}else{&a.server_id};
            let alliance=d.alianza && st.viking_notices.reserve(scope,x,y,true,now,ttl);
            (queued,alliance)
        };
        let ok=matches!(queued,Some(Ok(_)));
        if let Some(result)=queued {
            let msg=match result {Ok(_)=>"ayuda añadida a la cola".to_owned(),Err(e)=>e};
            self.log(&a.nombre,format!("Vikingo Nv.{tier} ({x},{y}) · {} · {msg}",col.id)).await;
        }
        if alliance {
            let mut target=alliance_control(&card);
            // Only a Viking-specific share dialog with a verified destination is allowed.
            if target.is_none() && self.viking_live(a).await {
                if let Some((sx,sy))=button(&card,&["share","compartir","share coordinates","compartir coordenadas"]){
                    if cli.tap(sx,sy).await.is_ok(){
                        sleep(Duration::from_millis(750)).await;
                        if let Ok((_,dialog))=self.fast_ocr(cli,None).await {
                            let low=i18n::join_tokens(&dialog);
                            if low.contains("viking") && i18n::parse_map_coords(&dialog)==Some((x,y)){
                                target=alliance_control(&dialog);
                            }
                        }
                    }
                }
            }
            let sent=if let Some((tx,ty))=target{self.viking_live(a).await && cli.tap(tx,ty).await.is_ok()}else{false};
            let msg=if sent{"petición de ayuda pulsada, entrega sin confirmar"}else{"botón de ayuda a la alianza sin verificar, envío omitido"};
            self.log(&a.nombre,format!("Vikingo Nv.{tier} ({x},{y}) · Alianza · {msg}")).await;
        }
        // Close Viking card / dialog cleanly so we never leave a popup open on screen.
        let _ = cli.back().await;
        sleep(Duration::from_millis(450)).await;
        ok
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn per_destination_dedup(){
        let mut m=Notices::default();
        for alliance in [false,true]{
            assert!(m.reserve("239",2,4,alliance,0,300));
            assert!(!m.reserve("239",2,4,alliance,299,300));
            assert!(m.reserve("397",2,4,alliance,299,300));
            assert!(m.reserve("239",2,4,alliance,300,300));
        }
    }
    #[test] fn alliance_requires_explicit_help(){
        let t=|v:&str|OcrToken{text:v.into(),x:2,y:4,conf:0.99};
        for ok in [
            "Pedir ayuda a la alianza",
            "Solicitar ayuda a la alianza",
            "Solicitar ayuda de la alianza",
            "Ask alliance for help",
            "Request alliance help",
        ] {
            assert_eq!(alliance_control(&[t(ok)]),Some((2,4)));
        }
        for word in ["Send","World","Alliance","Chat","Ask for help"]{assert_eq!(alliance_control(&[t(word)]),None)}
        assert_eq!(alliance_control(&[t("Player"),t("Ask alliance for help")]),None);
    }
    #[test] fn destinations_default_off_and_blank_collective_blocks_colectivo(){
        assert_eq!(Destinations::default(), Destinations{colectivo:false, alianza:false});
        assert_eq!(Destinations::default().label(), "Sin publicar");
        let mut a = AccountConfig {
            id: "a1".into(), nombre: "Test".into(), device: "127.0.0.1:5555".into(),
            puerto: 5555, rol: crate::models::RoleProfile::Farm, evony_pkg: "com.topgamesinc.evony".into(),
            width: 540, height: 960, modo: "rally".into(), corriendo: false,
            tareas: crate::models::AccountTasks::default(),
            rally_role: crate::models::InstanceRole::Joiner,
            capabilities: crate::models::InstanceCapabilities::default(),
            collective_id: None, collective_key: String::new(), server_id: "239".into(),
            seleccion_jefes: Default::default(), seleccion_jefes_unirse: Default::default(),
            seleccion_jefes_setter: Default::default(), listas_jefes_migradas: true,
            perfil_actualizado_en: String::new(),
        };
        a.tareas.boss_hunt.avisos_vikingos = Destinations { colectivo: true, alianza: true };
        // Without collective, colectivo is forced false while alianza stays true
        assert_eq!(Destinations::for_account(&a), Destinations { colectivo: false, alianza: true });
        assert_eq!(Destinations::for_account(&a).label(), "Alianza");
        a.collective_id = Some("srv239".into());
        assert_eq!(Destinations::for_account(&a), Destinations { colectivo: true, alianza: true });
        assert_eq!(Destinations::for_account(&a).label(), "Colectivo y Alianza");
    }
}
