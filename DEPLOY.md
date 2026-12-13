# Testar o deploy Linux com Docker

O contêiner recebe os arquivos por SFTP e calcula os hashes por SSH. O Patch Builder roda no Windows, fora do contêiner. As senhas são públicas e exclusivas para teste: mantenha a porta em `127.0.0.1` e não monte pastas de produção.

## Iniciar

Na raiz do projeto, com o Docker Desktop em modo Linux e o PowerShell 7:

```powershell
Get-Content -Raw Dockerfile | docker build -t patch-builder-deploy -
docker run -d --name patch-builder-deploy -p 127.0.0.1:2222:22 patch-builder-deploy
docker exec patch-builder-deploy ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub
```

O último comando mostra a impressão digital `SHA256:…` para conferir no primeiro acesso. Se o servidor ainda estiver gerando as chaves, aguarde a mensagem `Server listening` em `docker logs patch-builder-deploy`.

Para testar sem alterar as preferências usuais, na mesma janela:

```powershell
$env:PATCH_BUILDER_CONFIG_DIR = "$PWD\target\docker-profile"
cargo run
```

### Atualizar um contêiner de teste antigo

Se já criou `patch-builder-deploy` com o Dockerfile anterior, não precisa apagar o contêiner, os arquivos ou as chaves. Com o contêiner em execução, habilite o SFTP interno do OpenSSH e recarregue a configuração:

```powershell
docker exec patch-builder-deploy sh -ec 'cd /etc/ssh; if ! grep -q "^Subsystem sftp " sshd_config; then sed -i "1i Subsystem sftp internal-sftp" sshd_config; fi; /usr/sbin/sshd -t; kill -HUP 1'
```

A imagem nova inclui `b3sum`. Em um contêiner Alpine antigo, o deploy usa CRC32 automaticamente. Para habilitar BLAKE3 sem recriar o contêiner, execute `docker exec patch-builder-deploy apk add --no-cache b3sum`.

## Configurar o app

1. Escolha uma pasta **Source** com alguns arquivos pequenos e outra pasta **Update tree** fora dela. Execute **Build** quando houver alterações pendentes.
2. Clique na seta ao lado de **Deploy** e preencha:

| Campo | Valor |
| --- | --- |
| Server IP or hostname | `127.0.0.1` |
| Port | `2222` |
| Remote folder | `/home/deploy/update` |
| Username | `deploy` |
| Password | `patch-test` |
| Private key file e Key passphrase | Deixe em branco para testar só a senha |

3. Clique em **Save**, depois **Deploy**. Compare a impressão digital com a do contêiner antes de escolher **Trust & deploy**. Nos próximos envios basta **Deploy**, mesmo após reabrir o app.
4. Verifique a pasta e repita o deploy sem alterar nada. O resultado deve ser **Already up to date**.

```powershell
docker exec patch-builder-deploy ls -lR /home/deploy/update
```

Para simular corrupção sem mudar o tamanho nem o manifest, substitua `exemplo.txt.zip` pelo caminho de um ZIP de teste existente. O próximo deploy deve enviar só esse ZIP.

```powershell
docker exec patch-builder-deploy sh -c 'cd /home/deploy/update && test -f exemplo.txt.zip && printf XX | dd of=exemplo.txt.zip conv=notrunc'
```

## Chave privada ou chave mais senha

Cada contêiner gera uma chave de teste. Copie-a para uma pasta fora da Source e da Update tree:

```powershell
docker cp patch-builder-deploy:/root/test_key ./target/test_key
```

Selecione `target/test_key` em **Browse…** e informe `patch-key` em **Key passphrase**. Para usar só a chave, mantenha `deploy` e apague **Password**. Para exigir os dois fatores, use `both`, senha `patch-test`, a mesma chave e pasta `/home/both/update`.

O perfil fica em `Patch Builder/deploy.dat` dentro da pasta de configuração, protegido pelo usuário do Windows (DPAPI). O app guarda o caminho da chave, não seu conteúdo. **Forget connection** remove o perfil e a confiança salva. Se recriar o contêiner, confira a nova impressão digital, esqueça a conexão antiga e copie a nova chave. Em um servidor real, investigue qualquer mudança de identidade antes de prosseguir.

## Teste automatizado e limpeza

```powershell
cargo test linux_incremental_deploy -- --ignored
docker stop patch-builder-deploy
docker rm patch-builder-deploy
Remove-Item Env:PATCH_BUILDER_CONFIG_DIR
```

O teste usa uma pasta própria em `/tmp` no contêiner. Para reutilizar o mesmo servidor e as mesmas chaves, pare sem remover e use `docker start patch-builder-deploy`.

## Servidor real

O usuário precisa de leitura e escrita na pasta remota, execução de comandos SSH e SFTP com renomeação atômica (`posix-rename@openssh.com`). O app usa `sh`, `mkdir`, `flock`, `stat` e um dos comandos de comparação abaixo. `flock` impede dois deploys simultâneos na mesma pasta. Use uma pasta dedicada: arquivos publicados recebem permissão `0644`.

A cada conexão, o Builder escolhe **BLAKE3** se `b3sum` estiver no `PATH` do usuário SSH. Caso contrário, usa **CRC32** com o `cksum` POSIX, disponível no BusyBox e no GNU Coreutils. A modal mostra o algoritmo durante a comparação. O CRC32 do `cksum` inclui o comprimento do arquivo e difere do CRC32 do manifest. Serve para detectar alterações acidentais, não para autenticar conteúdo. Se o comando escolhido falhar, o deploy é interrompido.

O app compara os ZIPs listados no manifest local e o próprio `manifest.json`. Arquivos ausentes ou com tamanho diferente entram direto no envio. Para os demais, os dois computadores calculam o mesmo hash dos bytes reais em paralelo, sem baixar os ZIPs. A comparação relê os dados de mesmo tamanho a cada deploy; o tempo depende dos discos e CPUs. O app não remove arquivos extras. Substitui cada arquivo por renomeação e publica o manifest por último. Não há transação única da pasta: se houver interrupção, repita o deploy para concluir.
