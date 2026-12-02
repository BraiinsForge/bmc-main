// Copyright (C) 2025  Braiins Systems s.r.o.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.
//
// Braiins Systems s.r.o. and Braiins Forge s.r.o. each reserve the right
// to grant any party a license to this program, or any part thereof,
// under any terms, and such a grant shall be considered distinct from
// the grant above.

export const URLS = {
    defaultScreen: '/display',

    auth: {
        login: '/login',
    },

    pages: {
        initSetup: '/init_setup',

        display: {
            list: '/display',
            combined: {
                path: '/display/:id',
                getHref: (id: string) => `/display/${id}`,
            },
        },
        settings: '/settings',
        alarms: '/alarms',
        priceAlerts: '/price-alerts',
        notifications: '/notifications',
        network: '/network',
        accounts: '/accounts',
    },

    api: {
        supportArchive: '/api/get_support_archive',
        installWidgetPackage: '/api/install_widget_package',
        uploads: '/api/uploads',
    },

    external: {
        academy: 'https://academy.braiins.com/',
        bmcMainRepository: 'https://github.com/BraiinsForge/bmc-main',
        pool: { accessProfiles: 'https://pool.braiins.com/settings/access' },
        widgetsDirectory: 'https://braiins.com/hardware/braiins-deck-widgets',
    },
    boser: {
        dashboard: '/bos',
        configuration: '/bos/settings',
        system: '/bos/system',
        login: '/bos/login',
    },
} as const;
