# ZWO Camera Studio — contexte de reprise

Dernière mise à jour : 12 décembre 2026 (CET).
Dépôt de référence : https://github.com/trollix/zwo_webcam_studio
Branche : `main`. Dernier commit logiciel vérifié : `1712865` (native optional HTTPS support).

## Priorité immédiate — test en cours

**Ne pas redémarrer, mettre à jour ou modifier le Raspberry Pi avant le bilan du test.**

- Endurance initiale lancée le 11 décembre vers 23:33. À T+9 h 19 : service actif, 0 redémarrage, 158318 images, 5 FPS, RSS ~147,5 Mio, 43,8 °C, throttling 0x0.
- L'utilisateur rapporte environ 22 h de mobilisation de la caméra avant interruption par les opérations de mise à jour et de redémarrage. Pas de relevé final continu disponible ici ; ne pas assimiler cette durée à 22 h vérifiées sur un même binaire.
- Nouveau démarrage du service : 12 décembre à 16:56:12 CET. Relevé : NRestarts=0, MemoryCurrent non disponible, RAM système utilisée 371 Mio, disponible 3,3 Gio, swap 0, température 45,7 °C, throttling 0x0.
- Décision de reprise : ne pas imposer 24 h supplémentaires ; faire un bilan après environ 2 h sous HTTPS (vers 18:56 CET le 12 décembre). Les deux périodes ne constituent pas un test continu de 24 h sur la dernière version.
- Prochaine action technique : relevés en lecture seule et vérification vidéo/authentification après reboot, sans interrompre le service. Ne pas refaire les validations acquises sans justification.

## État vérifié

- Caméra ZWO ASI662MC, Raspberry Pi `pi-zwo`, dépôt local `~/zwo_webcam_studio`. Développement Rust, cibles Linux ARM64 et macOS ARM64.
- GitHub Actions run `48992138921` : succès Ubuntu 24.04 ARM et macOS 15 (respectivement 1 min 26 s et 2 min 12 s).
- Commits : `8341e4f` distribution externe MediaMTX vérifiée ; `3b7bff3` contrôles HTTPS pendant upgrades ; `7007a82` CI ; `544ca63` conversion C char portable ; `1712865` HTTPS natif optionnel.
- Pi mis à jour vers `1712865` via git fast-forward. Script de mise à jour exécuté avec succès (service actif, auth HTTP obligatoire, hash Argon2id présent, RTSP lisible). La sortie de compilation locale de ce commit n'est pas conservée ici.
- Authentification et changement de mot de passe via UI validés précédemment ; migration/finalisation rapportée effectuée. Ne jamais enregistrer de mot de passe ou de clé privée ici.
- HTTPS testé avec `curl --cacert` sur le port 8080 : HTTP/2 401, Basic realm ZWO Camera Studio, cache-control no-store. Certificat et identité IP vérifiés.
- Firefox : vidéo initialement bloquée par le certificat autosigné ; après acceptation manuelle des exceptions sur 8888 et 8889, vidéo de nouveau visible. Validation individuelle HLS et WebRTC non explicitement confirmée.
- Reboot effectué ; service redémarré à 16:56:12. Validation navigateur après reboot à confirmer.

## Configuration déployée

Service `zwo-camera-studio`, utilisateur `zwo-studio`, groupe `zwo-camera`, groupe supplémentaire `video`.
Binaire `/opt/zwo-camera-studio/zwo-camera-studio`, commande `serve`.
Configuration réseau `/etc/zwo-camera-studio/network.toml`, configuration caméra `/var/lib/zwo-camera-studio/config.toml`, vidéo `/var/lib/zwo-camera-studio/video.toml`.

- Web bind 0.0.0.0, HTTPS 8080, RTSP 8554 (non chiffré), HLS HTTPS 8888, signalisation WebRTC HTTPS 8889, UDP WebRTC 8189.
- TLS : `tls_cert` et `tls_key` absolus, tous deux nécessaires. Certificat autosigné de test : `/etc/zwo-camera-studio/tls/cert.pem`, clé `/etc/zwo-camera-studio/tls/key.pem`. Même certificat utilisé par MediaMTX. Aucun changement systemd nécessaire.
- Sauvegarde de configuration avant TLS : `/etc/zwo-camera-studio/network.toml.pre-tls` (création prévue par procédure ; existence à vérifier avant usage).
- Dernière sauvegarde de mise à jour annoncée : `/var/backups/zwo-camera-studio/update.Y7j039P7`.
- Fichiers non suivis sur Pi : `test.mp4`, `test.png`, `vendor/zwo/linux-arm64/` ; ne pas supprimer automatiquement.

## Commandes de bilan (lecture seule)

```bash
systemctl is-active zwo-camera-studio
systemctl show zwo-camera-studio -p NRestarts -p MemoryCurrent -p ActiveEnterTimestamp
free -h
vcgencmd measure_temp
vcgencmd get_throttled
ps -eo pid,comm,%cpu,%mem,rss,etime | grep -E 'zwo-camera|mediamtx|ffmpeg'
journalctl -u zwo-camera-studio -n 40 --no-pager
```

## Suite RC1 (après le bilan)

- Confirmer vidéo HLS et WebRTC séparément et authentification après reboot.
- Vérifier mise à jour avec TLS actif et rollback selon les scripts et documents existants ; ne pas présumer que ces essais sont déjà réalisés.
- Vérifier la feuille de route réelle avant de décider de publier RC1.
- UX TLS : trois exceptions manuelles de navigateur non satisfaisantes ; certificat de confiance ou point d'entrée HTTPS unique à étudier, pas de décision d'architecture prise.
- Réduction des logs acquisition de 5 s à 60 s proposée précédemment ; état de réalisation à vérifier.

## Documentation et méthode de reprise

Documents déjà suivis : ARCHITECTURE.md, LOGGING.md, PASSWORDS.md, PORTABLE.md, ROADMAP.md, SPECIFICATION.md, TLS.md, TRANSLATIONS.md, licenses/THIRD-PARTY.md. Les lire selon le sujet ; ne pas dupliquer leur contenu.

1. Au début de chaque conversation, lire ce fichier et vérifier le dépôt, le dernier commit et les tests en cours avant toute action.
2. Procéder étape par étape et attendre les résultats. Distinguer vérifié, rapporté, hypothèse et décision ouverte.
3. Actualiser ce fichier après chaque jalon, avant toute opération interrompant un test et avant chaque changement de conversation. Le versionner dans GitHub.
4. Ne jamais imposer un nouveau test déjà validé sans raison technique. Respecter les deux plateformes ARM64.
5. En cas de divergence, le dépôt et les résultats des commandes font foi. Ce fichier est une synthèse de travail, non une preuve exhaustive des tests.
