# 3. Fundo 3D cai no Progman padrao quando o rs-desktop nao existe

Status: aceito (2026-12-29)

## Contexto

`backdrop::desktop()` procurava só a janela `Progman` com título `rs-desktop`, criada pelo
WinRust (rust-explorer) que reparenta os icones. Em máquinas sem esse reparenting — o caso
desta LTSC — a janela não existe, o grupo "3D backdrop" do menu ficava permanentemente
desabilitado e `--fundo` fechava na hora ("sem Progman rs-desktop").

## Decisão

`desktop()` tenta `rs-desktop` primeiro e cai para o `Progman` padrão do Windows
(`FindWindowW("Progman", null)`). O `refresh()` (mensagem 0x052C) que já existia acorda o
WorkerW do shell, então o resto do fluxo (host WorkerW, cena, mouse) não muda.

## Consequências

- O grupo do menu e o processo do fundo funcionam em qualquer máquina, com ou sem WinRust.
- Sem icones visíveis no Progman padrão a cena fica centralizada (o check do SysListView32
  já tratava esse caso).
- Se o WinRust existir, ele continua vencendo: `rs-desktop` é procurado antes.