# Local integration fixture only. Never expose these accounts to a network.
FROM alpine:3.22
RUN apk add --no-cache openssh-server openssh-keygen b3sum \
    && adduser -D deploy && adduser -D both \
    && printf 'deploy:patch-test\nboth:patch-test\n' | chpasswd \
    && printf '%s\n' 'PermitRootLogin no' 'PasswordAuthentication yes' \
        'KbdInteractiveAuthentication no' 'HostKey /etc/ssh/ssh_host_ed25519_key' \
        'Subsystem sftp internal-sftp' 'DisableForwarding yes' \
        'Match User both' '    AuthenticationMethods publickey,password' \
        > /etc/ssh/sshd_config
EXPOSE 22
CMD set -eu; \
    ssh-keygen -A; \
    if [ ! -f /root/test_key ]; then \
        ssh-keygen -q -t ed25519 -N patch-key -f /root/test_key; \
        for user in deploy both; do \
            mkdir -p /home/$user/.ssh; \
            cp /root/test_key.pub /home/$user/.ssh/authorized_keys; \
            chown -R $user:$user /home/$user/.ssh; \
        done; \
    fi; \
    exec /usr/sbin/sshd -D -e
