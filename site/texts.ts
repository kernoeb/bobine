export interface Texts {
  name: string;
  title: string;
  description: string;
  lead: string;
  source: string;
  sample: string;
  write: string;
  stored: string;
  size: [string, string];
  link: string;
  key: string;
  local: string;
  screens: [string, string];
  editorAlt: string;
  readerAlt: string;
  facts: [string, string][];
  install: string;
  image: string;
  copy: string;
  copied: string;
  proxy: string;
  compose: string;
  settings: string;
  origin?: string;
  versions: string;
  report: string;
  language: string;
}

export const texts: Record<'en' | 'fr' | 'es', Texts> = {
  en: {
    name: 'English',
    title: 'Bobine, a self-hosted encrypted pastebin',
    description:
      'Share text, code and files with end-to-end encryption. The key stays in the link, so the server cannot read them. Open source and self-hosted.',
    lead: 'Share text, code and files through a link. Your browser encrypts them first, so the server cannot read them. Open source and self-hosted.',
    source: 'Source on GitHub',
    sample: 'The door code is 4071.\nSee you on Friday!',
    write: 'What you write',
    stored: 'What the server stores',
    size: ['', ' bytes. Padding hides the real length of your text.'],
    link: 'The link you share',
    key: 'The key is the part after #. Browsers never send it to the server.',
    local: 'Write a message to try it. This demo runs in your browser and sends nothing.',
    screens: [
      'Text, Markdown, code or a file',
      'The format is detected automatically. You can also attach a file of any type.',
    ],
    editorAlt: 'The Bobine editor in light mode, with notes in Markdown',
    readerAlt: 'The same notes opened from the link, in dark mode',
    facts: [
      ['Burn after reading', 'With this option, the paste is deleted after the first read.'],
      ['Expiry', 'A link can expire after 1 hour, 1 day or 1 week, or stay until you delete it.'],
      ['Passphrase', 'You can add a passphrase. The reader needs it to open the link.'],
      ['Upload password', 'The server’s administrator can require a password to create links.'],
      ['Private previews', 'In a chat, the preview of a link never shows the title or the content.'],
      ['Open source', 'The code and the encryption format are public on GitHub, under the MIT licence.'],
    ],
    install: 'Install',
    image: 'The Docker image is 2.8 MB, for amd64 and arm64. Bobine only uses a few megabytes of memory.',
    copy: 'Copy',
    copied: 'Copied',
    proxy: 'HTTPS is required. Point your reverse proxy (Caddy, Traefik, Nginx…) to port 8080.',
    compose: 'Example with Docker Compose',
    settings: 'Server configuration',
    origin: 'Bobine is French for a spool of thread. And every pastebin needs a bin.',
    versions: 'All versions',
    report: 'Report a problem',
    language: 'Language',
  },
  fr: {
    name: 'Français',
    title: 'Bobine, partage chiffré de textes et de fichiers',
    description:
      'Partagez du texte, du code ou un fichier. Votre navigateur chiffre le contenu avant l’envoi. Open source et self-hostable.',
    lead: 'Partagez du texte, du code ou un fichier. Votre navigateur chiffre le contenu avant l’envoi. Open source et self-hostable.',
    source: 'Code source sur GitHub',
    sample: 'Le code de la porte est le 4071.\nOn se voit vendredi.',
    write: 'Message',
    stored: 'Sur le serveur',
    size: ['', ' octets. La longueur réelle du message est masquée.'],
    link: 'Le lien à partager',
    key: 'La clé de déchiffrement est placée après le #. Le navigateur ne l’envoie jamais au serveur.',
    local: 'Écrivez un message pour tester. Aucune donnée n’est envoyée.',
    screens: [
      'Texte, Markdown, code ou fichier',
      'Le format est détecté automatiquement. Vous pouvez également joindre un fichier de n’importe quel type.',
    ],
    editorAlt: 'L’éditeur de Bobine en thème clair, avec des notes en Markdown',
    readerAlt: 'Les mêmes notes ouvertes depuis le lien, en thème sombre',
    facts: [
      ['Lecture unique', 'Le texte ou le fichier peut être supprimé automatiquement à sa première ouverture.'],
      ['Expiration', 'Un lien peut expirer au bout d’une heure, d’un jour ou d’une semaine.'],
      ['Phrase secrète', 'Pour plus de sécurité, protégez l’accès au lien avec une phrase secrète.'],
      ['Création des liens', 'L’administrateur du serveur peut exiger un mot de passe pour créer un lien.'],
      ['Aperçu des liens', 'Quand vous partagez un lien, l’aperçu (embed) n’affiche ni le titre ni le contenu.'],
      ['Open source', 'Le code et le format de chiffrement sont publics sur GitHub, sous licence MIT.'],
    ],
    install: 'Installation',
    image: 'L’image Docker (amd64 et arm64) pèse 2,8 Mo. Bobine ne consomme que quelques mégaoctets de mémoire.',
    copy: 'Copier',
    copied: 'Copié',
    proxy: 'Le HTTPS est obligatoire. Configurez votre reverse proxy (Caddy, Traefik, Nginx…) vers le port 8080.',
    compose: 'Exemple avec Docker Compose',
    settings: 'Configuration du serveur',
    versions: 'Historique des versions',
    report: 'Signaler un problème',
    language: 'Langue',
  },
  es: {
    name: 'Español',
    title: 'Bobine, textos y archivos cifrados en tu propio servidor',
    description:
      'Comparte texto, código y archivos con cifrado de extremo a extremo. La clave se queda en el enlace y nunca llega al servidor. De código abierto y autoalojado.',
    lead: 'Comparte texto, código y archivos con un enlace. Tu navegador los cifra antes de enviarlos, así que el servidor no puede leerlos. De código abierto y autoalojado.',
    source: 'Código en GitHub',
    sample: 'El código de la puerta es 4071.\n¡Hasta el viernes!',
    write: 'Lo que escribes',
    stored: 'Lo que guarda el servidor',
    size: ['', ' bytes. El relleno oculta la longitud real del texto.'],
    link: 'El enlace que compartes',
    key: 'La clave es la parte que va después de #. El navegador nunca la envía al servidor.',
    local: 'Escribe un mensaje para probar. Esta demostración funciona en tu navegador y no envía nada.',
    screens: [
      'Texto, Markdown, código o un archivo',
      'El formato se detecta automáticamente. También puedes adjuntar un archivo de cualquier tipo.',
    ],
    editorAlt: 'El editor de Bobine en tema claro, con notas en Markdown',
    readerAlt: 'Las mismas notas abiertas desde el enlace, en tema oscuro',
    facts: [
      ['Borrar al leer', 'Con esta opción, el texto o el archivo se borra después de abrirlo una vez.'],
      ['Caducidad', 'Un enlace puede caducar al cabo de 1 hora, 1 día o 1 semana.'],
      ['Contraseña', 'Puedes añadir una contraseña, que se pedirá al abrir el enlace.'],
      ['Creación de enlaces', 'El administrador del servidor puede exigir una contraseña para crear enlaces.'],
      ['Vista previa de los enlaces', 'En un chat, la vista previa nunca muestra el título ni el contenido.'],
      ['Código abierto', 'El código y el formato de cifrado son públicos en GitHub, con licencia MIT.'],
    ],
    install: 'Instalación',
    image: 'La imagen de Docker (amd64 y arm64) ocupa 2,8 MB. Bobine solo usa unos pocos megabytes de memoria.',
    copy: 'Copiar',
    copied: 'Copiado',
    proxy: 'HTTPS es obligatorio. Configura tu proxy inverso (Caddy, Traefik, Nginx…) hacia el puerto 8080.',
    compose: 'Ejemplo con Docker Compose',
    settings: 'Configuración del servidor',
    origin: '«Bobine» significa bobina de hilo en francés.',
    versions: 'Historial de versiones',
    report: 'Informar de un problema',
    language: 'Idioma',
  },
};
