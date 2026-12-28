# Loopback only. All keys, HTTP fixtures and repositories live in the guest.
{ pkgs, ... }:
let
  probe = "/opt/keyveil-programs/bin/microvm";
  server = "keyveil-test-https";
  dir = "/run/${server}";
  config = pkgs.writeText "keyveil-git-nginx.conf" ''
    daemon off;
    pid ${dir}/server.pid;
    error_log /dev/null;
    events {}
    http {
      access_log off;
      client_body_temp_path ${dir}/client;
      proxy_temp_path ${dir}/proxy;
      fastcgi_temp_path ${dir}/fastcgi;
      uwsgi_temp_path ${dir}/uwsgi;
      scgi_temp_path ${dir}/scgi;
      server {
        listen 127.0.0.1:8443 ssl;
        ssl_certificate ${dir}/cert;
        ssl_certificate_key ${dir}/key;
        location ^~ /redirect.git/ { return 302 https://127.0.0.1:8443/test.git/info/refs?service=git-upload-pack; }
        location / {
          auth_basic "Git";
          auth_basic_user_file ${dir}/users;
          fastcgi_pass unix:/run/fcgiwrap-keyveil-git.sock;
          fastcgi_param SCRIPT_FILENAME ${pkgs.gitMinimal}/libexec/git-core/git-http-backend;
          fastcgi_param REQUEST_METHOD $request_method;
          fastcgi_param QUERY_STRING $query_string;
          fastcgi_param CONTENT_TYPE $content_type;
          fastcgi_param CONTENT_LENGTH $content_length;
          fastcgi_param GIT_HTTP_EXPORT_ALL 1;
          fastcgi_param GIT_PROJECT_ROOT ${dir};
          fastcgi_param PATH_INFO $uri;
          fastcgi_param REMOTE_USER $remote_user;
          fastcgi_param REMOTE_ADDR $remote_addr;
          fastcgi_param HTTP_GIT_PROTOCOL $http_git_protocol;
        }
      }
    }
  '';
in
{
  environment.systemPackages = [
    pkgs.gitMinimal
    pkgs.openssl
  ];
  users.groups.${server} = { };
  users.users.${server} = {
    isSystemUser = true;
    group = server;
    uid = 1305;
  };
  services.fcgiwrap.instances.keyveil-git = {
    process = {
      user = server;
      group = server;
    };
    socket = {
      user = server;
      group = server;
    };
  };
  systemd.services.keyveil-managed-https = {
    requires = [
      "keyveil-managed-install.service"
      "fcgiwrap-keyveil-git.socket"
    ];
    after = [
      "keyveil-managed-install.service"
      "fcgiwrap-keyveil-git.socket"
    ];
    serviceConfig = {
      User = server;
      Group = server;
      UMask = "0077";
      LimitCORE = 0;
      RuntimeDirectory = server;
      RuntimeDirectoryMode = "0700";
      WorkingDirectory = dir;
      ExecStartPre = [
        "${probe} seed-git"
        "+${pkgs.coreutils}/bin/install -m0444 ${dir}/cert /run/keyveil-test-ca.pem"
      ];
      ExecStart = "${pkgs.nginx}/bin/nginx -p ${dir} -c ${config} -e /dev/null";
      StandardOutput = "journal+console";
      StandardError = "journal+console";
    };
  };
  services.keyveil.credentialBroker.git = {
    enable = true;
    repositories = [
      "https://127.0.0.1:8443/test.git"
      "https://127.0.0.1:8443/redirect.git"
      "https://localhost:8443/test.git"
    ];
    caFile = "/run/keyveil-test-ca.pem";
  };
}
