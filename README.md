# Controlador de Monitores & Áudio

Aplicativo nativo em **Rust para Windows** que vive na bandeja do sistema (System Tray) com um painel flutuante estilo **EarTrumpet** para controlar rapidamente seus **3 monitores** e todos os **dispositivos/aplicativos de áudio**.

## Recursos

### Monitores (Windows CCD API — `QueryDisplayConfig` / `SetDisplayConfig`)
- **Mapa visual interativo** dos monitores conectados (inclusive os desativados), mostrando nome real, resolução, taxa de atualização (Hz), monitor principal e grupos duplicados.
- **Ligar / Desligar** qualquer monitor individualmente em 1 clique (com proteção contra desligar o único monitor ativo).
- **Definir Principal** e **reordenar monitores horizontalmente** (`← Esq / Dir →`) preservando o alinhamento relativo.
- **Duplicar com outro monitor** ou **Estender** (separar um monitor duplicado).
- **Modo Exclusivo (Somente este)** para focar em 1 monitor rapidamente.
- **Ações rápidas**: *Estender Todos* e *Duplicar Todos* (também disponíveis clicando com o botão direito no ícone da bandeja).

### Áudio (Windows WASAPI + `IPolicyConfig`)
- **Troca rápida de saída padrão** em 1 clique (altera Console, Multimídia e Comunicações simultaneamente).
- **Volume geral + mudo** para cada dispositivo de saída e microfone.
- **Mixer por aplicativo** (estilo EarTrumpet): controle individual de volume e mudo para cada aplicativo aberto (Chrome, Discord, Spotify, jogos, Sons do Sistema, etc.).
- **Scroll do mouse** sobre qualquer slider ajusta o volume de 4% em 4%.

### Perfis Rápidos (Monitor + Áudio juntos)
- Salve a combinação atual de **topologia dos 3 monitores + dispositivo de áudio padrão** (ex.: *Trabalho*, *Jogos*, *Filme*) e aplique tudo em 1 clique.
- Os perfis ficam salvos em `%APPDATA%\controlador-monitor\presets.json`.

## Como compilar e executar

```powershell
# Compilar versão otimizada (sem janela de console)
cargo build --release

# Executar o aplicativo na bandeja do sistema
.\target\release\controlador-monitor.exe

# Inspecionar monitores e dispositivos de áudio detectados no terminal (modo debug)
cargo run -- --probe
```

## Dicas de uso
- **Clique esquerdo** no ícone da bandeja: abre/fecha o painel rápido acima da barra de tarefas.
- **Clique direito** no ícone da bandeja: menu rápido (*Abrir Painel Completo*, *Abrir Painel Rápido*, *Estender Todos*, *Duplicar Todos*, *Fechar*).
- **Painel Completo Desktop**: janela redimensionável com navegação lateral (*Visão Geral*, *Monitores*, *Mixer de Áudio*, *Perfis Rápidos*), atalhos `Ctrl+1..4` e `F5` para atualizar. Fechar a janela (`X`) apenas oculta de volta para a bandeja.
- **Botão Fixar (📌)** no painel rápido: mantém o flyout aberto mesmo ao clicar fora; tecla `Esc` oculta na hora.
- Para iniciar junto com o Windows, crie um atalho de `target\release\controlador-monitor.exe` na pasta `Win + R` → `shell:startup`.
