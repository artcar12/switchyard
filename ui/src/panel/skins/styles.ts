// Every skin's CSS (each file's rules are scoped to its own classes). Imported by main.tsx after
// panel.css, so the skins come after the shared rules; a glob here rather than in main.tsx, since
// Vite hoists a glob's imports to the top of the module that holds it.
import.meta.glob('./*.css', { eager: true });
